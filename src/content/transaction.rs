//! Crash-recoverable publication of catalog content. Caller owns the instance lock.
//! The live tree is untouched until all old files, new files and the journal are synced.
use super::{ContentIndex, sharing};
use crate::mods::ContentKind;
use crate::storage::{ensure_unlinked, replace_file};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use tempfile::{NamedTempFile, TempDir};

const PENDING: &str = ".content-transaction";
const JOURNAL: &str = "journal.json";
const COMMITTED: &str = "committed";
const MAX_JOURNAL: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Blob { size: u64, hash: String }

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Destination {
    Content { kind: ContentKind, name: String },
    Index,
}
#[derive(Serialize, Deserialize)]
struct Entry {
    destination: Destination,
    before: Option<Blob>,
    after: Option<Blob>,
}
#[derive(Serialize, Deserialize)]
struct Journal { version: u8, entries: Vec<Entry> }

fn ordinary(path: &Path) -> Result<Option<fs::Metadata>> {
    match path.symlink_metadata() {
        Ok(meta) => {
            ensure_unlinked(path, &meta)?;
            Ok(Some(meta))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}
fn directory(path: &Path) -> Result<()> {
    ensure!(ordinary(path)?.is_some_and(|meta| meta.is_dir()), "Недопустимая папка транзакции: {}",path.display());
    Ok(())
}
fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    // Windows does not permit sync_all on a typical directory handle.
    // Atomic same-volume renames and synced file contents cover process interruption.
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
fn fingerprint(path: &Path) -> Result<Option<Blob>> {
    let Some(meta) = ordinary(path)? else {return Ok(None)};
    ensure!(meta.is_file(),"Недопустимый файл транзакции: {}",path.display());
    let (size,hash)=sharing::fingerprint(path,io::sink(),sharing::MAX_FILE)?;
    Ok(Some(Blob{size,hash}))
}
fn copy_synced(from: &Path,to: &Path) -> Result<Blob> {
    let Some(expected)=fingerprint(from)? else {anyhow::bail!("Файл транзакции отсутствует: {}",from.display())};
    let mut out=File::options().write(true).create_new(true).open(to)?;
    let (size,hash)=sharing::fingerprint(from,&mut out,sharing::MAX_FILE)?;
    out.sync_all()?;
    let actual=Blob{size,hash};
    ensure!(actual==expected,"Файл изменён при копировании: {}",from.display());
    Ok(actual)
}
fn destination(folder: &Path, target: &Destination) -> Result<PathBuf> {
    directory(folder)?;
    match target {
        Destination::Index => Ok(folder.join("content.json")),
        Destination::Content {kind,name} => {
            ensure!(kind.status(name).is_some(),"Недопустимое имя дополнения в журнале: {name}");
            let game=folder.join("game");
            directory(&game)?;
            let dir=game.join(kind.folder());
            directory(&dir)?;
            Ok(dir.join(name))
        }
    }
}
fn identify(folder: &Path, path: &Path) -> Result<Destination> {
    let relative=path.strip_prefix(folder).context("Файл дополнения вне сборки")?;
    let mut parts=relative.components();
    ensure!(parts.next().is_some_and(|p| p.as_os_str()=="game"),"Неверный путь дополнения");
    let category=parts.next().context("Нет каталога дополнения")?;
    let kind=[ContentKind::Mod,ContentKind::Shader,ContentKind::Resourcepack]
        .into_iter().find(|k| category.as_os_str()==k.folder()).context("Неизвестный каталог дополнения")?;
    let name=parts.next().and_then(|p| p.as_os_str().to_str()).context("Нет имени дополнения")?;
    ensure!(parts.next().is_none() && kind.status(name).is_some(),"Недопустимое имя дополнения");
    let result=Destination::Content{kind,name:name.to_owned()};
    let _=destination(folder,&result)?;
    Ok(result)
}
fn slot(root:&Path,side:&str,n:usize)->PathBuf {root.join(format!("{side}-{n}"))}
fn key(target: &Destination) -> String {
    match target {
        Destination::Index => "index".into(),
        Destination::Content{kind,name} => format!("{}:{}",kind.folder(),name.to_lowercase()),
    }
}
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file=File::options().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
fn read_journal(pending:&Path)->Result<Journal>{
    directory(pending)?;
    let path=pending.join(JOURNAL);
    ensure!(ordinary(&path)?.is_some_and(|meta|meta.is_file()),"Журнал обновления отсутствует");
    let mut bytes=Vec::new();
    File::open(path)?.take(MAX_JOURNAL+1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64<=MAX_JOURNAL,"Журнал обновления слишком велик");
    let journal:Journal=serde_json::from_slice(&bytes)?;
    ensure!(journal.version==1,"Неизвестная версия журнала обновления");
    ensure!(matches!(journal.entries.last().map(|e| &e.destination),Some(Destination::Index)),"В журнале отсутствует индекс");
    let mut seen=BTreeMap::new();
    for entry in &journal.entries {
        ensure!(seen.insert(key(&entry.destination),()).is_none(),"Повторный файл в журнале обновления");
        if let Destination::Content{kind,name}=&entry.destination {
            ensure!(kind.status(name).is_some(),"Недопустимое имя дополнения в журнале");
        }
        for blob in [&entry.before,&entry.after].into_iter().flatten() {
            ensure!(blob.size<=sharing::MAX_FILE && blob.hash.len()==128 && blob.hash.bytes().all(|b|b.is_ascii_hexdigit()),"Недопустимая контрольная сумма транзакции");
        }
    }
    Ok(journal)
}
fn retire(folder:&Path,pending:&Path)->Result<()> {
    let retired=TempDir::new_in(folder)?;
    fs::rename(pending,retired.path().join("retired"))?;
    if let Err(error)=sync_directory(folder) {
        let saved=retired.keep();
        return Err(error.context(format!("Копии журнала сохранены в {}",saved.display())));
    }
    // Only the retired transaction, never the active instance, is removed by TempDir.
    Ok(())
}
fn replace_from(source:&Path,target:&Path,expected:&Blob,had_target:bool)->Result<()> {
    ensure!(fingerprint(source)?.as_ref()==Some(expected),"Повреждена сохранённая копия: {}",source.display());
    let parent=target.parent().context("Нет папки назначения")?;
    let mut staged=NamedTempFile::new_in(parent)?;
    let (size,hash)=sharing::fingerprint(source,&mut staged,sharing::MAX_FILE)?;
    ensure!((Blob{size,hash})==*expected,"Копия изменилась во время восстановления");
    staged.as_file().sync_all()?;
    if had_target {
        staged.persist(target)?;
    } else {
        staged.persist_noclobber(target)?;
    }
    sync_directory(parent)?;
    Ok(())
}
fn transition(folder:&Path,pending:&Path,i:usize,entry:&Entry,forward:bool)->Result<()> {
    let target=destination(folder,&entry.destination)?;
    let (from,to,side)=if forward {(&entry.before,&entry.after,"new")} else {(&entry.after,&entry.before,"old")};
    let current=fingerprint(&target)?;
    if &current==to {return Ok(())}
    ensure!(&current==from,"Файл изменён вне транзакции: {}. Исходная копия сохранена.",target.display());
    match to {
        Some(blob)=>replace_from(&slot(pending,side,i),&target,blob,current.is_some())?,
        None=>{
            fs::remove_file(&target)?;
            sync_directory(target.parent().context("Нет папки назначения")?)?;
        }
    }
    Ok(())
}

pub(super) fn recover(folder:&Path)->Result<()> {
    let pending=folder.join(PENDING);
    if ordinary(&pending)?.is_none() {return Ok(())}
    let journal=read_journal(&pending)?;
    let marker=pending.join(COMMITTED);
    if let Some(meta)=ordinary(&marker)? {
        ensure!(meta.is_file() && meta.len()==10 && fs::read(&marker)?==b"committed\n","Повреждён маркер обновления");
        return retire(folder,&pending);
    }
    let mut failures=Vec::new();
    // Try every original, even if a single destination was modified by something else.
    for (i,entry) in journal.entries.iter().enumerate().rev() {
        if let Err(error)=transition(folder,&pending,i,entry,false) {failures.push(format!("{error:#}"));}
    }
    ensure!(failures.is_empty(),"Восстановление не завершено. Копии сохранены в {}:\n{}", pending.display(),failures.join("\n"));
    retire(folder,&pending)
}

pub(super) fn publish(folder:&Path, originals:Vec<(PathBuf,String)>, staged:Vec<(NamedTempFile,PathBuf,String)>, index:&ContentIndex)->Result<()> {
    directory(folder)?;
    let folder=folder.canonicalize()?;
    recover(&folder)?;
    let preparing=TempDir::new_in(&folder)?;
    let pending=folder.join(PENDING);
    let mut entries:Vec<Entry>=Vec::new();
    let mut positions=BTreeMap::new();
    for (path, expected) in originals {
        let target=identify(&folder,&path)?;
        let name=key(&target);
        ensure!(!positions.contains_key(&name),"Повторный исходный файл обновления");
        let i=entries.len();
        let blob=copy_synced(&destination(&folder,&target)?,&slot(preparing.path(),"old",i))?;
        ensure!(blob.hash.eq_ignore_ascii_case(&expected),"Исходный файл изменён после проверки");
        positions.insert(name,i);
        entries.push(Entry{destination:target,before:Some(blob),after:None});
    }
    for (temp,path,expected) in staged {
        let target=identify(&folder,&path)?;
        let name=key(&target);
        let i=if let Some(&i)=positions.get(&name) {
            ensure!(entries[i].destination==target && entries[i].after.is_none(),"Конфликт имён файлов дополнений");
            i
        }else{
            ensure!(fingerprint(&destination(&folder,&target)?)?.is_none(),"Файл назначения уже существует");
            let i=entries.len();
            positions.insert(name,i);
            entries.push(Entry{destination:target,before:None,after:None});
            i
        };
        let blob=copy_synced(temp.path(),&slot(preparing.path(),"new",i))?;
        ensure!(blob.hash.eq_ignore_ascii_case(&expected),"Подготовленный файл повреждён");
        entries[i].after=Some(blob);
    }
    let i=entries.len();
    let target=Destination::Index;
    let path=destination(&folder,&target)?;
    let before=if fingerprint(&path)?.is_some(){Some(copy_synced(&path,&slot(preparing.path(),"old",i))?)}else{None};
    let next=slot(preparing.path(),"new",i);
    write_new(&next,&serde_json::to_vec_pretty(index)?)?;
    let after=fingerprint(&next)?;
    entries.push(Entry{destination:target,before,after});
    let journal=Journal{version:1,entries};
    let data=serde_json::to_vec(&journal)?;
    ensure!(data.len() as u64<=MAX_JOURNAL,"Журнал обновления слишком велик");
    write_new(&preparing.path().join(JOURNAL),&data)?;
    sync_directory(preparing.path())?;
    fs::rename(preparing.path(),&pending)?;
    sync_directory(&folder)?;

    let result=(|| -> Result<()>{
        for (i,entry) in journal.entries.iter().enumerate(){transition(&folder,&pending,i,entry,true)?;}
        // Publish the commit marker atomically after the new index and all files.
        replace_file(&pending.join(COMMITTED),|f|Ok(f.write_all(b"committed\n")?))?;
        sync_directory(&pending)?;
        Ok(())
    })();
    if let Err(error)=result {
        if let Err(recovery)=recover(&folder) {
            return Err(error.context(format!("Не удалось восстановить обновление: {recovery:#}")));
        }
        return Err(error);
    }
    // A failed retirement leaves a committed journal; the next access safely finishes cleanup.
    if let Err(error)=retire(&folder,&pending){eprintln!("Обновление установлено; очистка журнала отложена: {error:#}");}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup()->Result<TempDir>{
        let dir=TempDir::new()?;
        fs::create_dir_all(dir.path().join("game/mods"))?;
        Ok(dir)
    }
    fn content(name:&str)->Destination{Destination::Content{kind:ContentKind::Mod,name:name.into()}}
    fn fixture(folder:&Path,entries:Vec<(Destination,Option<&[u8]>,Option<&[u8]>)>)->Result<Journal>{
        let pending=folder.join(PENDING);
        fs::create_dir(&pending)?;
        let mut journal=Journal{version:1,entries:vec![]};
        for (i,(dest,old,new)) in entries.into_iter().enumerate(){
            let before=if let Some(old)=old{
                write_new(&destination(folder,&dest)?,old)?;
                let saved=slot(&pending,"old",i);
                write_new(&saved,old)?;
                fingerprint(&saved)?
            } else {None};
            let after=if let Some(new)=new{
                let saved=slot(&pending,"new",i);
                write_new(&saved,new)?;
                fingerprint(&saved)?
            } else {None};
            journal.entries.push(Entry{destination:dest,before,after});
        }
        write_new(&pending.join(JOURNAL),&serde_json::to_vec(&journal)?)?;
        Ok(journal)
    }
    #[test]
    fn recovers_partial_publication_and_index_after_restart()->Result<()>{
        for changed in 0..=4 {
            let dir=setup()?;
            let journal=fixture(dir.path(),vec![
                (content("old.jar"),Some(b"previous"),None),
                (content("fresh.jar"),None,Some(b"new")),
                (content("same.jar"),Some(b"before"),Some(b"after")),
                (Destination::Index,Some(b"old index"),Some(b"new index")),
            ])?;
            let pending=dir.path().join(PENDING);
            // Power/process interruption is represented by an on-disk prefix, not live rollback.
            for (i,entry) in journal.entries.iter().enumerate().take(changed){
                transition(dir.path(),&pending,i,entry,true)?;
            }
            recover(dir.path())?;
            recover(dir.path())?;
            assert_eq!(fs::read(dir.path().join("game/mods/old.jar"))?,b"previous");
            assert!(!dir.path().join("game/mods/fresh.jar").exists());
            assert_eq!(fs::read(dir.path().join("game/mods/same.jar"))?,b"before");
            assert_eq!(fs::read(dir.path().join("content.json"))?,b"old index");
            assert!(!pending.exists());
        }
        Ok(())
    }
    #[test]
    fn damaged_target_retains_copies_but_does_not_block_recovery_of_other_entries()->Result<()>{
        let dir=setup()?;
        let journal=fixture(dir.path(),vec![
            (content("first.jar"),Some(b"one"),Some(b"two")),
            (content("second.jar"),Some(b"three"),Some(b"four")),
            (Destination::Index,None,Some(b"{}")),
        ])?;
        let pending=dir.path().join(PENDING);
        for (i,entry) in journal.entries.iter().enumerate(){transition(dir.path(),&pending,i,entry,true)?;}
        fs::write(dir.path().join("game/mods/second.jar"),b"external")?;
        assert!(recover(dir.path()).is_err());
        assert_eq!(fs::read(dir.path().join("game/mods/first.jar"))?,b"one");
        assert_eq!(fs::read(dir.path().join("game/mods/second.jar"))?,b"external");
        assert_eq!(fs::read(slot(&pending,"old",1))?,b"three");
        assert!(!dir.path().join("content.json").exists());
        fs::write(dir.path().join("game/mods/second.jar"),b"four")?;
        recover(dir.path())?;
        assert_eq!(fs::read(dir.path().join("game/mods/second.jar"))?,b"three");
        Ok(())
    }
    #[test]
    fn committed_transaction_survives_cleanup_interruption()->Result<()>{
        let dir=setup()?;
        let journal=fixture(dir.path(),vec![
            (content("mod.jar"),Some(b"old"),Some(b"new")),
            (Destination::Index,None,Some(b"{}")),
        ])?;
        let pending=dir.path().join(PENDING);
        for (i,entry) in journal.entries.iter().enumerate(){transition(dir.path(),&pending,i,entry,true)?;}
        write_new(&pending.join(COMMITTED),b"committed\n")?;
        recover(dir.path())?;
        assert_eq!(fs::read(dir.path().join("game/mods/mod.jar"))?,b"new");
        assert_eq!(fs::read(dir.path().join("content.json"))?,b"{}");
        assert!(!pending.exists());
        Ok(())
    }
    #[test]
    fn public_transaction_preserves_files_and_rejects_stale_original()->Result<()>{
        let dir=setup()?;
        let folder=dir.path().canonicalize()?;
        let old=folder.join("game/mods/old.jar");
        fs::write(&old,b"original")?;
        let new=folder.join("game/mods/new.jar");
        let make_staged=||->Result<(NamedTempFile,PathBuf,String)>{
            let mut temp=NamedTempFile::new_in(new.parent().unwrap())?;
            temp.write_all(b"replacement")?;
            temp.as_file().sync_all()?;
            let hash=fingerprint(temp.path())?.unwrap().hash;
            Ok((temp,new.clone(),hash))
        };
        assert!(publish(&folder,vec![(old.clone(),"wrong".into())],vec![make_staged()?],&ContentIndex::new()).is_err());
        assert_eq!(fs::read(&old)?,b"original");
        assert!(!new.exists());
        let hash=fingerprint(&old)?.unwrap().hash;
        publish(&folder,vec![(old.clone(),hash)],vec![make_staged()?],&ContentIndex::new())?;
        assert!(!old.exists());
        assert_eq!(fs::read(&new)?,b"replacement");
        assert!(!folder.join(PENDING).exists());
        Ok(())
    }
    #[test]
    fn journal_refuses_path_escape_before_any_live_write()->Result<()>{
        let dir=setup()?;
        let pending=dir.path().join(PENDING);
        fs::create_dir(&pending)?;
        let journal=Journal{version:1,entries:vec![Entry{destination:content("../escape.jar"),before:None,after:None},Entry{destination:Destination::Index,before:None,after:None}]};
        write_new(&pending.join(JOURNAL),&serde_json::to_vec(&journal)?)?;
        assert!(recover(dir.path()).is_err());
        assert!(pending.is_dir());
        Ok(())
    }
}

