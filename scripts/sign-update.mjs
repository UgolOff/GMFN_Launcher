import { createHash, createPrivateKey, createPublicKey, sign } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const [version, directory, keyFile, buildNumber = '1'] = process.argv.slice(2);
const build = Number(buildNumber);
if (!/^\d+\.\d+\.\d+(\.\d+)?$/.test(version ?? '') || !directory || !keyFile ||
    !/^[1-9][0-9]*$/.test(buildNumber) || build > 0xffff_ffff) {
  throw new Error('Usage: node scripts/sign-update.mjs VERSION RELEASE_DIR PRIVATE_KEY_FILE [BUILD_NUMBER]');
}

const key = createPrivateKey(readFileSync(keyFile));
const publicKey = readFileSync(new URL('../updater/public-key.txt', import.meta.url), 'utf8').trim();
const derived = createPublicKey(key).export({ type: 'spki', format: 'der' }).subarray(-32).toString('base64');
if (key.asymmetricKeyType !== 'ed25519' || derived !== publicKey) {
  throw new Error('The signing key does not match updater/public-key.txt.');
}

const files = ['WebView2Loader.dll', 'gmfn-desktop.exe', 'GMFN-Launcher.exe'].map(name => {
  const bytes = readFileSync(join(directory, name));
  if (bytes.length === 0 || bytes.length > 256 * 1024 * 1024) throw new Error(`Invalid file size: ${name}`);
  return { name, size: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex') };
});
const payload = Buffer.from(JSON.stringify({ version, build, files }));
writeFileSync(join(directory, 'update-win-x64.json'), JSON.stringify({
  payload: payload.toString('base64'),
  signature: sign(null, payload, key).toString('base64'),
}) + '\n');
