/**
 * TORI Download Manager — Fail-Closed Release Metadata & Checksum Generator (V2)
 *
 * Reads the authoritative version directly from workspace manifests (Cargo.toml,
 * src-tauri/tauri.conf.json, ui/package.json, ui/package-lock.json), enforces
 * SemVer > 1.0.9, rejects stale v1.0.9 and Gate 38.9B debug binaries, verifies
 * PE32+ x86_64 architecture, enforces RC vs stable channel isolation, and
 * validates real Minisign Ed25519 signatures.
 */

const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const { execFileSync } = require('child_process');

const DEFAULT_PROJECT_ROOT = path.resolve(__dirname, '..');
const PUBLISHED_BASELINE_VERSION = '1.0.9';
const EXPECTED_UPDATER_KEY_ID = 'CDC23D8CC8DA5397';
const DEFAULT_GITHUB_OWNER = 'robijoychakma375-hash';
const DEFAULT_GITHUB_REPO = 'tori-download-manager';
const PE_MACHINE_AMD64 = 0x8664;
const PE_MAGIC_PE32_PLUS = 0x020b;

const STALE_V109_HASHES = {
  desktop: '65ee31ccd6b0a1a88f823844966bd64fb9832ac9ef589087823c65417c91e999',
  nativeHost: '90cbb76fe03c42b03736df78262b3486068f410d604c664d5e22fd4c7247479f',
  cli: 'f25c29376e27d3a1025bbc39d09bae273c21d1fa6da4b62f44e0eea93a6ac368',
};

const KNOWN_DEBUG_QA_HASHES = {
  desktop: '5521b84b00e42eb63c719cf4b8ee6cbd282e24857e03dfbc1bdb31e8f3d306b0',
  nativeHost: '02080b2103ec8cb9bcc606ad786889ea450095181fb5b6b231239f0189656f6f',
};

function parseSemver(ver) {
  if (typeof ver !== 'string') {
    throw new Error(`Version must be a string, got ${typeof ver}`);
  }
  const m = ver.trim().match(/^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/);
  if (!m) {
    throw new Error(`Invalid SemVer string: "${ver}"`);
  }
  const major = Number(m[1]);
  const minor = Number(m[2]);
  const patch = Number(m[3]);
  const prerelease = m[4]
    ? m[4].split('.').map((p) => (/^\d+$/.test(p) ? Number(p) : p))
    : [];
  return { raw: ver.trim(), major, minor, patch, prerelease };
}

function compareSemver(aStr, bStr) {
  const a = parseSemver(aStr);
  const b = parseSemver(bStr);
  for (const field of ['major', 'minor', 'patch']) {
    if (a[field] !== b[field]) return a[field] > b[field] ? 1 : -1;
  }
  if (a.prerelease.length === 0 && b.prerelease.length === 0) return 0;
  if (a.prerelease.length === 0) return 1;
  if (b.prerelease.length === 0) return -1;
  const maxLen = Math.max(a.prerelease.length, b.prerelease.length);
  for (let i = 0; i < maxLen; i++) {
    const ai = a.prerelease[i];
    const bi = b.prerelease[i];
    if (ai === undefined) return -1;
    if (bi === undefined) return 1;
    if (ai === bi) continue;
    const aNum = typeof ai === 'number';
    const bNum = typeof bi === 'number';
    if (aNum && !bNum) return -1;
    if (!aNum && bNum) return 1;
    return ai > bi ? 1 : -1;
  }
  return 0;
}

function parseWorkspaceCargoVersion(cargoTomlPath) {
  const raw = fs.readFileSync(cargoTomlPath, 'utf8');
  const secMatch = raw.match(/\[workspace\.package\]([\s\S]*?)(?:\r?\n\[|$)/);
  if (!secMatch) {
    throw new Error(`Missing [workspace.package] section in ${cargoTomlPath}`);
  }
  const verMatch = secMatch[1].match(/^\s*version\s*=\s*"([^"]+)"/m);
  if (!verMatch) {
    throw new Error(`Missing workspace.package.version in ${cargoTomlPath}`);
  }
  return verMatch[1].trim();
}

function readAuthoritativeVersions(projectRoot = DEFAULT_PROJECT_ROOT) {
  const cargoTomlPath = path.join(projectRoot, 'Cargo.toml');
  const tauriConfPath = path.join(projectRoot, 'src-tauri', 'tauri.conf.json');
  const uiPkgPath = path.join(projectRoot, 'ui', 'package.json');
  const uiLockPath = path.join(projectRoot, 'ui', 'package-lock.json');

  const cargoVersion = parseWorkspaceCargoVersion(cargoTomlPath);
  const tauriConf = JSON.parse(fs.readFileSync(tauriConfPath, 'utf8'));
  const tauriVersion = String(tauriConf.version || '').trim();
  const uiPkg = JSON.parse(fs.readFileSync(uiPkgPath, 'utf8'));
  const uiVersion = String(uiPkg.version || '').trim();
  let uiLockVersion = uiVersion;
  if (fs.existsSync(uiLockPath)) {
    const uiLock = JSON.parse(fs.readFileSync(uiLockPath, 'utf8'));
    uiLockVersion = String(uiLock.version || '').trim();
    const rootPkgVer = uiLock.packages && uiLock.packages[''] ? String(uiLock.packages[''].version || '').trim() : '';
    if (rootPkgVer && rootPkgVer !== uiLockVersion) {
      throw new Error(`ui/package-lock.json internal version mismatch (${uiLockVersion} vs ${rootPkgVer})`);
    }
  }

  const versions = { cargoVersion, tauriVersion, uiVersion, uiLockVersion };
  const unique = new Set(Object.values(versions));
  if (unique.size !== 1 || !cargoVersion) {
    throw new Error(`Manifest version mismatch detected: ${JSON.stringify(versions)}`);
  }
  parseSemver(cargoVersion);
  return { version: cargoVersion, versions, tauriConf };
}

function computeSha256(filePath) {
  const h = crypto.createHash('sha256');
  const fd = fs.openSync(filePath, 'r');
  const buf = Buffer.allocUnsafe(1024 * 1024);
  try {
    let n = 0;
    while ((n = fs.readSync(fd, buf, 0, buf.length, null)) > 0) {
      h.update(buf.subarray(0, n));
    }
  } finally {
    fs.closeSync(fd);
  }
  return h.digest('hex').toLowerCase();
}

function assertPeHeader(filePath, { requirePe32PlusAmd64 = true } = {}) {
  const fd = fs.openSync(filePath, 'r');
  try {
    const st = fs.fstatSync(fd);
    if (st.size < 256) {
      throw new Error(`Executable ${path.basename(filePath)} is too small (${st.size} bytes) to be a valid PE`);
    }
    const hdr = Buffer.alloc(Math.min(st.size, 4096));
    fs.readSync(fd, hdr, 0, hdr.length, 0);
    if (hdr.readUInt16LE(0) !== 0x5a4d) {
      throw new Error(`Missing MZ header in ${path.basename(filePath)}`);
    }
    const peOff = hdr.readUInt32LE(0x3c);
    if (peOff + 26 > hdr.length || hdr.subarray(peOff, peOff + 4).toString('ascii') !== 'PE\0\0') {
      throw new Error(`Invalid PE header in ${path.basename(filePath)}`);
    }
    const machine = hdr.readUInt16LE(peOff + 4);
    const magic = hdr.readUInt16LE(peOff + 24);
    const isAmd64 = machine === PE_MACHINE_AMD64 && magic === PE_MAGIC_PE32_PLUS;
    const isX86NsisStub = machine === 0x014c && magic === 0x010b;
    if (requirePe32PlusAmd64 ? !isAmd64 : (!isAmd64 && !isX86NsisStub)) {
      throw new Error(
        `Architecture mismatch in ${path.basename(filePath)}: machine=0x${machine.toString(16)}, magic=0x${magic.toString(16)}`,
      );
    }
  } finally {
    fs.closeSync(fd);
  }
}

function assertPe64Executable(filePath, expectedArch = 'x86_64') {
  if (expectedArch !== 'x86_64') {
    throw new Error(`Unsupported target architecture "${expectedArch}" (only x86_64 supported)`);
  }
  assertPeHeader(filePath, { requirePe32PlusAmd64: true });
}

function parseMinisignPubKey(pubB64) {
  if (!pubB64 || typeof pubB64 !== 'string') {
    throw new Error('Missing plugins.updater.pubkey in tauri.conf.json');
  }
  const decoded = Buffer.from(pubB64.trim(), 'base64').toString('utf8').trim();
  const lines = decoded.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
  if (lines.length < 2 || !lines[0].startsWith('untrusted comment:')) {
    throw new Error('Invalid Tauri updater minisign public key format');
  }
  const pkRaw = Buffer.from(lines[1], 'base64');
  if (pkRaw.length !== 42 || pkRaw.subarray(0, 2).toString('ascii') !== 'Ed') {
    throw new Error(`Invalid Ed25519 minisign public key length/alg (${pkRaw.length})`);
  }
  const keyIdLeHex = Buffer.from(pkRaw.subarray(2, 10)).reverse().toString('hex').toUpperCase();
  const keyIdRaw = pkRaw.subarray(2, 10);
  const spki = Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), pkRaw.subarray(10, 42)]);
  return { keyIdRaw, keyIdLeHex, publicKey: crypto.createPublicKey({ key: spki, format: 'der', type: 'spki' }) };
}

function validateMinisignSignature(payloadPath, sigText, expectedPubKeyB64) {
  if (!sigText || typeof sigText !== 'string' || !sigText.trim()) {
    throw new Error('Empty signature content');
  }
  if (/^[0-9a-f]{64}$/i.test(sigText.trim())) {
    throw new Error('Signature is a raw SHA-256 hex digest, not a Minisign signature');
  }
  const trimmed = sigText.trim();
  const decoded = trimmed.startsWith('untrusted comment:')
    ? trimmed
    : Buffer.from(trimmed, 'base64').toString('utf8').trim();
  const lines = decoded.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
  if (lines.length < 2 || !lines[0].startsWith('untrusted comment:')) {
    throw new Error('Invalid Minisign signature header');
  }
  const sigRaw = Buffer.from(lines[1], 'base64');
  if (sigRaw.length !== 74) {
    throw new Error(`Invalid Minisign signature binary length: expected 74, got ${sigRaw.length}`);
  }
  const alg = sigRaw.subarray(0, 2).toString('ascii');
  if (alg !== 'ED' && alg !== 'Ed') {
    throw new Error(`Unsupported Minisign signature algorithm: ${alg}`);
  }
  const { keyIdRaw, publicKey } = parseMinisignPubKey(expectedPubKeyB64);
  if (!sigRaw.subarray(2, 10).equals(keyIdRaw)) {
    throw new Error('Signature KeyID does not match configured plugins.updater.pubkey');
  }
  const payload = fs.readFileSync(payloadPath);
  const sigBytes = sigRaw.subarray(10, 74);
  const msg = alg === 'ED' ? crypto.createHash('blake2b512').update(payload).digest() : payload;
  if (!crypto.verify(null, msg, publicKey, sigBytes)) {
    throw new Error(`Cryptographic Ed25519 signature verification FAILED for ${path.basename(payloadPath)}`);
  }
  const trustedLine = lines[2] || '';
  if (lines.length >= 4 && trustedLine.startsWith('trusted comment: ')) {
    const tc = trustedLine.slice('trusted comment: '.length);
    const gsig = Buffer.from(lines[3], 'base64');
    if (!crypto.verify(null, Buffer.concat([sigBytes, Buffer.from(tc, 'utf8')]), publicKey, gsig)) {
      throw new Error(`Minisign trusted-comment signature verification FAILED for ${path.basename(payloadPath)}`);
    }
  }
  return { alg, trustedComment: trustedLine };
}

function getSigningKeyPath() {
  const home = process.env.USERPROFILE || process.env.HOME || '';
  const keyPath = path.join(home, '.tori-keys', 'tori-updater.key');
  return fs.existsSync(keyPath) ? keyPath : null;
}

function getSigningPassword(keyPath) {
  if (process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD) {
    return process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;
  }
  const pwdFile = `${keyPath}.pwd`;
  return fs.existsSync(pwdFile) ? fs.readFileSync(pwdFile, 'utf8').trim() : '';
}

function loadOrSignSignature(targetFile, { allowSign = false, expectedPubKey }) {
  const sigFile = `${targetFile}.sig`;
  let sigRaw = null;
  if (fs.existsSync(sigFile)) {
    const targetStat = fs.statSync(targetFile);
    const sigStat = fs.statSync(sigFile);
    if (sigStat.mtimeMs < targetStat.mtimeMs) {
      throw new Error(`Stale signature file (${sigFile} is older than ${targetFile})`);
    }
    sigRaw = fs.readFileSync(sigFile, 'utf8').trim();
  } else if (allowSign) {
    const keyPath = getSigningKeyPath();
    if (!keyPath) {
      throw new Error('Signing requested, but ~/.tori-keys/tori-updater.key was not found');
    }
    const pwd = getSigningPassword(keyPath);
    execFileSync('cargo', ['tauri', 'signer', 'sign', targetFile, '-f', keyPath, '-p', pwd], { stdio: 'pipe' });
    if (!fs.existsSync(sigFile)) {
      throw new Error(`Expected signature file was not created: ${sigFile}`);
    }
    sigRaw = fs.readFileSync(sigFile, 'utf8').trim();
  } else {
    throw new Error(`Missing required signature artifact: ${sigFile}`);
  }

  validateMinisignSignature(targetFile, sigRaw, expectedPubKey);
  return sigRaw;
}

function resolveInstallerPath(installerDir, version) {
  if (!fs.existsSync(installerDir)) {
    throw new Error(`Installer directory does not exist: ${installerDir}`);
  }
  const candidates = [
    `TORI.Download.Manager_${version}_x64-setup.exe`,
    `TORI Download Manager_${version}_x64-setup.exe`,
  ];
  for (const name of candidates) {
    const full = path.join(installerDir, name);
    if (fs.existsSync(full)) return full;
  }
  throw new Error(
    `Missing x64 NSIS setup executable for version ${version} in ${installerDir} (checked: ${candidates.join(', ')})`,
  );
}

function generateReleaseMetadata(options = {}) {
  const projectRoot = path.resolve(options.projectRoot || DEFAULT_PROJECT_ROOT);
  const { version, tauriConf } = readAuthoritativeVersions(projectRoot);
  if (options.targetVersion && options.targetVersion !== version) {
    throw new Error(`Version mismatch: --target-version=${options.targetVersion} != manifest=${version}`);
  }
  if (compareSemver(version, PUBLISHED_BASELINE_VERSION) <= 0) {
    throw new Error(`Release version ${version} must be strictly > baseline ${PUBLISHED_BASELINE_VERSION}`);
  }

  const targetArch = options.arch || 'x86_64';
  if (targetArch !== 'x86_64') {
    throw new Error(`Invalid architecture "${targetArch}": Windows x64 requires x86_64`);
  }

  const parsed = parseSemver(version);
  const isPrerelease = parsed.prerelease.length > 0;
  const channel = options.channel || (isPrerelease ? 'rc' : 'stable');
  if (!['rc', 'stable'].includes(channel)) {
    throw new Error(`Invalid release channel "${channel}"`);
  }
  if (isPrerelease && channel === 'stable') {
    throw new Error(`Refusing to emit stable public latest.json for prerelease version ${version}; use --channel rc`);
  }
  if (!isPrerelease && channel === 'rc') {
    throw new Error(`Stable SemVer ${version} must use --channel stable`);
  }

  const pubkey = tauriConf?.plugins?.updater?.pubkey;
  const pubInfo = parseMinisignPubKey(pubkey);
  const endpoints = tauriConf?.plugins?.updater?.endpoints || [];
  if (!Array.isArray(endpoints) || endpoints.length === 0 || !endpoints[0].startsWith('https://')) {
    throw new Error('Invalid or missing HTTPS plugins.updater.endpoints in tauri.conf.json');
  }
  if (pubInfo.keyIdLeHex !== EXPECTED_UPDATER_KEY_ID && !options.allowCustomPubKey) {
    throw new Error(`Configured updater KeyID ${pubInfo.keyIdLeHex} differs from expected ${EXPECTED_UPDATER_KEY_ID}`);
  }

  const releaseDir = path.resolve(options.outDir || path.join(projectRoot, 'target', 'release'));
  const installerDir = path.resolve(options.installerDir || path.join(releaseDir, 'bundle', 'nsis'));
  const binDir = path.resolve(options.binDir || releaseDir);

  if (/[\\\/]debug(?:[\\\/]|$)/i.test(binDir) || /[\\\/]debug[\\\/]/i.test(installerDir)) {
    throw new Error(`UPD-11 debug binary rejection: refusing debug directory (${binDir})`);
  }

  const provPath = path.join(binDir, 'build-provenance.json');
  if (!options.skipProvenanceCheck) {
    if (!fs.existsSync(provPath)) {
      throw new Error(`UPD-11 release provenance missing: ${provPath}`);
    }
    const prov = JSON.parse(fs.readFileSync(provPath, 'utf8'));
    if (prov.profile !== 'release' || prov.version !== version) {
      throw new Error(`UPD-11 release provenance mismatch: profile=${prov.profile}, version=${prov.version}`);
    }
  }

  fs.mkdirSync(releaseDir, { recursive: true });
  const installerPath = resolveInstallerPath(installerDir, version);
  assertPeHeader(installerPath, { requirePe32PlusAmd64: false });
  const installerBaseName = path.basename(installerPath);
  const dotNormalizedName = installerBaseName.replace(/ /g, '.');
  const signature = loadOrSignSignature(installerPath, {
    allowSign: Boolean(options.allowSign),
    expectedPubKey: pubkey,
  });

  const binArtifacts = [];
  for (const [label, fname] of [
    ['desktop', 'tori-download-manager.exe'],
    ['nativeHost', 'tdm-native-host.exe'],
    ['cli', 'tdm-cli.exe'],
    ['processGuard', 'tdm-process-guard.exe'],
  ]) {
    const p = path.join(binDir, fname);
    if (!fs.existsSync(p)) {
      throw new Error(`Missing required ${label} release executable in ${binDir}: ${fname}`);
    }
    assertPe64Executable(p, targetArch);
    const sha = computeSha256(p);
    if (STALE_V109_HASHES[label] && sha === STALE_V109_HASHES[label]) {
      throw new Error(`Refusing stale v1.0.9 ${fname} binary (sha256=${sha})`);
    }
    if (KNOWN_DEBUG_QA_HASHES[label] && sha === KNOWN_DEBUG_QA_HASHES[label]) {
      throw new Error(`UPD-11 refusing debug QA ${fname} binary inside release metadata (sha256=${sha})`);
    }
    binArtifacts.push({ label, path: p, sha256: sha });
  }

  const owner = options.owner || DEFAULT_GITHUB_OWNER;
  const repo = options.repo || DEFAULT_GITHUB_REPO;
  const expectedPrefix = `https://github.com/${owner}/${repo}/releases/download/v${version}/`;
  const downloadUrl = options.overrideUrl || `${expectedPrefix}${dotNormalizedName}`;
  if (!downloadUrl.startsWith(expectedPrefix) || /\s/.test(downloadUrl) || !downloadUrl.endsWith(`/${dotNormalizedName}`)) {
    throw new Error(`Malformed or mismatched release download URL: ${downloadUrl}`);
  }

  const releaseNotesPath = options.releaseNotesPath || path.join(projectRoot, 'RELEASE_NOTES.md');
  const releaseNotes = fs.existsSync(releaseNotesPath)
    ? fs.readFileSync(releaseNotesPath, 'utf8')
    : `TORI Download Manager v${version}`;

  const manifestFileName = channel === 'rc' ? 'rc_latest.json' : 'latest.json';
  const manifestPath = path.join(releaseDir, manifestFileName);
  const manifestObj = {
    version,
    notes: releaseNotes,
    pub_date: options.pubDate || new Date().toISOString(),
    platforms: {
      'windows-x86_64': { signature, url: downloadUrl },
      'windows-x86_64-nsis': { signature, url: downloadUrl },
    },
  };
  fs.writeFileSync(manifestPath, `${JSON.stringify(manifestObj, null, 2)}\n`, 'utf8');

  const checksumTargets = [
    installerPath,
    `${installerPath}.sig`,
    ...binArtifacts.map((b) => b.path),
    manifestPath,
  ];
  const checksumLines = checksumTargets.map(
    (itemPath) => `${computeSha256(itemPath).toUpperCase()}  ${path.basename(itemPath)}`,
  );
  const checksumPath = path.join(releaseDir, 'SHA256SUMS.txt');
  fs.writeFileSync(checksumPath, `${checksumLines.join('\n')}\n`, 'utf8');

  return {
    version,
    channel,
    manifestFileName,
    manifestPath,
    checksumPath,
    installerPath,
    downloadUrl,
    keyId: pubInfo.keyIdLeHex,
    verifiedBinaries: binArtifacts,
  };
}

function parseCliArgs(argv) {
  const opts = {};
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--channel') opts.channel = argv[++i];
    else if (arg === '--target-version') opts.targetVersion = argv[++i];
    else if (arg === '--out-dir') opts.outDir = argv[++i];
    else if (arg === '--installer-dir') opts.installerDir = argv[++i];
    else if (arg === '--bin-dir') opts.binDir = argv[++i];
    else if (arg === '--arch') opts.arch = argv[++i];
    else if (arg === '--release-notes') opts.releaseNotesPath = argv[++i];
    else if (arg === '--sign') opts.allowSign = true;
    else if (arg === '--project-root') opts.projectRoot = argv[++i];
    else throw new Error(`Unknown argument: ${arg}`);
  }
  return opts;
}

if (require.main === module) {
  try {
    const res = generateReleaseMetadata(parseCliArgs(process.argv.slice(2)));
    console.log(JSON.stringify(res, null, 2));
  } catch (err) {
    console.error(`[FAIL-CLOSED] ${err.message}`);
    process.exit(1);
  }
}

module.exports = {
  PUBLISHED_BASELINE_VERSION,
  EXPECTED_UPDATER_KEY_ID,
  STALE_V109_HASHES,
  KNOWN_DEBUG_QA_HASHES,
  parseSemver,
  compareSemver,
  parseWorkspaceCargoVersion,
  readAuthoritativeVersions,
  assertPe64Executable,
  parseMinisignPubKey,
  validateMinisignSignature,
  generateReleaseMetadata,
};
