use super::*;
use std::io::{BufReader, Seek, SeekFrom};
use zip::{CompressionMethod, ZipWriter, read::read_zipfile_from_stream, write::SimpleFileOptions};

// A ZIP resource pack is itself a valid loose input. Only GMFN companion archives are unpacked.
const COMMENT: &str = "GMFN local files v1";

fn member_name(file: &SharedFile) -> String {
    format!("{}/{}", file.kind.folder(), file.name)
}

pub(super) fn write(path: &Path, folder: &Path, files: &[SharedFile]) -> Result<()> {
    let path = std::path::absolute(path)?;
    let parent = path.parent().context("Выберите имя ZIP")?;
    ensure!(
        !parent.canonicalize()?.starts_with(folder.canonicalize()?),
        "Сохраните ZIP за пределами исходной сборки"
    );
    replace_file(&path, |out| {
        let mut archive = ZipWriter::new(out);
        archive.set_comment(COMMENT);
        for file in files.iter().filter(|f| f.pin.is_none()) {
            let name = member_name(file);
            archive.start_file(
                &name,
                SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Stored)
                    .large_file(file.size >= u32::MAX.into()),
            )?;
            let (size, hash) =
                fingerprint(&folder.join("game").join(name), &mut archive, file.size)?;
            ensure!(
                size == file.size && hash == file.hash.selector(),
                "Файл {} изменился во время экспорта",
                file.name
            );
        }
        archive.finish()?;
        Ok(())
    })
}

fn destination(game: &Path, file: &SharedFile) -> Result<File> {
    let dir = game.join(file.kind.folder());
    fs::create_dir_all(&dir)?;
    Ok(File::create_new(dir.join(&file.name))?)
}

fn import_archive(
    path: &Path,
    needed: &[(usize, &SharedFile)],
    game: &Path,
    hashes: &mut [String],
) -> Result<()> {
    let mut input = File::open(path)?;
    let size = input.metadata()?.len();
    // Check the standard ZIP end record's comment, without loading a foreign central directory.
    let mut tail = [0; 22 + COMMENT.len()];
    if size < tail.len() as u64 {
        return Ok(());
    }
    input.seek(SeekFrom::End(-(tail.len() as i64)))?;
    input.read_exact(&mut tail)?;
    if !tail.starts_with(b"PK\x05\x06")
        || tail[20..22] != (COMMENT.len() as u16).to_le_bytes()
        || &tail[22..] != COMMENT.as_bytes()
    {
        return Ok(());
    }
    let total: u64 = needed.iter().map(|(_, f)| f.size).sum();
    ensure!(
        size <= total + (1 << 20),
        "Архив больше локальных файлов из ссылки"
    );
    input.rewind()?;
    let mut reader = BufReader::new(input);
    let members: HashMap<_, _> = needed
        .iter()
        .map(|&(i, f)| (member_name(f), (i, f)))
        .collect();
    while let Some(mut entry) = read_zipfile_from_stream(&mut reader)? {
        let (i, file) = members
            .get(entry.name())
            .context("Лишний файл в ZIP: он не указан в ссылке как локальный")?;
        ensure!(
            hashes[*i].is_empty() && entry.size() == file.size,
            "Повтор или неверный размер в ZIP: {}",
            file.name
        );
        let (size, hash) = fingerprint_reader(&mut entry, destination(game, file)?, file.size)?;
        ensure!(
            size == file.size && file.hash.matches(&hash),
            "Не совпадает SHA-512 файла {} в ZIP",
            file.name
        );
        hashes[*i] = hash;
    }
    Ok(())
}

pub(super) fn install(
    files: &[SharedFile],
    inputs: &[PathBuf],
    game: &Path,
    hashes: &mut [String],
) -> Result<()> {
    ensure!(inputs.len() <= MAX_FILES, "Слишком много локальных файлов");
    let needed: Vec<_> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.pin.is_none())
        .collect();
    if needed.is_empty() {
        return Ok(());
    }
    let mut loose = HashMap::new();
    for path in inputs {
        ensure!(regular_file(path)?, "Выберите обычный JAR или ZIP");
        let size = path.metadata()?.len();
        if needed.iter().any(|(_, f)| f.size == size) {
            let (_, hash) = fingerprint(path, io::sink(), size)?;
            if needed
                .iter()
                .any(|(_, f)| f.size == size && f.hash.matches(&hash))
            {
                loose.insert((size, hash), path);
                continue;
            }
        }
        import_archive(path, &needed, game, hashes)?;
    }
    for (i, file) in needed {
        if !hashes[i].is_empty() {
            continue;
        }
        let mut copies = loose
            .iter()
            .filter(|((size, hash), _)| *size == file.size && file.hash.matches(hash));
        let ((_, scanned), path) = copies.next().with_context(|| {
            format!(
                "Нужен ZIP отправителя или локальная копия {} с указанным SHA-512",
                file.name
            )
        })?;
        ensure!(
            copies.next().is_none(),
            "Для {} выбрано несколько разных подходящих файлов",
            file.name
        );
        let (size, hash) = fingerprint(path, destination(game, file)?, file.size)?;
        ensure!(
            size == file.size && &hash == scanned,
            "Файл {} изменился",
            file.name
        );
        hashes[i] = hash;
    }
    Ok(())
}
