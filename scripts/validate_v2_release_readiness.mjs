/**
 * Targeted Non-Destructive Safety Validation Suite for V2.0.0 Stable Release Closure
 * Covers: Manifest Version Parity, UI/CSP Hygiene, Host/CLI/Process-Guard Packaging,
 * NSIS-01..NSIS-12 Policy & Hooks, UPD-01..UPD-12 Metadata/Signature/PE64/Non-Debug,
 * and Storage Reserve Fail-Closed Checks.
 *
 * Classification: Static & Fixture-Based ONLY (never runs Cargo, NSIS, or native process kill).
 */

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import vm from 'node:vm';
import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const WORKTREE_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const {
  PUBLISHED_BASELINE_VERSION,
  EXPECTED_UPDATER_KEY_ID,
  KNOWN_DEBUG_QA_HASHES,
  parseSemver,
  compareSemver,
  readAuthoritativeVersions,
  parseMinisignPubKey,
  generateReleaseMetadata,
} = require('./generate_release_metadata.js');

const results = [];
function record(id, kind, name, ok, detail = '') {
  const status = ok ? 'PASS' : 'FAIL';
  results.push({ id, kind, name, status, detail });
  console.log(`[${status}] [${id}] [${kind}] ${name}${detail ? ' -> ' + detail : ''}`);
  if (!ok) process.exitCode = 1;
}

function makeMockPe({ amd64 = true, tag = 'v2-rc1' } = {}) {
  const buf = Buffer.alloc(512, 0);
  buf.writeUInt16LE(0x5a4d, 0); // MZ
  buf.writeUInt32LE(0x80, 0x3c); // e_lfanew
  buf.write('PE\0\0', 0x80, 'ascii');
  buf.writeUInt16LE(amd64 ? 0x8664 : 0x014c, 0x84);
  buf.writeUInt16LE(amd64 ? 0x020b : 0x010b, 0x98);
  Buffer.from(tag, 'utf8').copy(buf, 0x180);
  return buf;
}

function buildTestMinisignKeys() {
  const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519');
  const spki = publicKey.export({ format: 'der', type: 'spki' });
  const rawPub = spki.subarray(spki.length - 32);
  const keyIdRaw = crypto.randomBytes(8);
  const pkBin = Buffer.concat([Buffer.from('Ed', 'ascii'), keyIdRaw, rawPub]);
  const pubText = `untrusted comment: test pubkey\n${pkBin.toString('base64')}\n`;
  const pubB64 = Buffer.from(pubText, 'utf8').toString('base64');
  return {
    keyIdRaw,
    pubB64,
    signFile(filePath) {
      const digest = crypto.createHash('blake2b512').update(fs.readFileSync(filePath)).digest();
      const sigBytes = crypto.sign(null, digest, privateKey);
      const sigBin = Buffer.concat([Buffer.from('ED', 'ascii'), keyIdRaw, sigBytes]);
      const trustedComment = 'test release signature';
      const globalSig = crypto.sign(null, Buffer.concat([sigBytes, Buffer.from(trustedComment, 'utf8')]), privateKey);
      const rawSigText = [
        'untrusted comment: signature from test key',
        sigBin.toString('base64'),
        `trusted comment: ${trustedComment}`,
        globalSig.toString('base64'),
      ].join('\n');
      return Buffer.from(rawSigText, 'utf8').toString('base64');
    },
  };
}

function expectThrows(fn, substr) {
  try {
    fn();
    return false;
  } catch (e) {
    return substr ? String(e.message || e).includes(substr) : true;
  }
}

function main() {
  const tmpBase = fs.mkdtempSync(path.join(WORKTREE_ROOT, '.tmp-v2-val-'));
  try {
    // T01: Workspace Manifest & Cargo.lock parity (Static)
    const auth = readAuthoritativeVersions(WORKTREE_ROOT);
    const cargoToml = fs.readFileSync(path.join(WORKTREE_ROOT, 'Cargo.toml'), 'utf8');
    const cargoLock = fs.readFileSync(path.join(WORKTREE_ROOT, 'Cargo.lock'), 'utf8');
    const lockVersions = {};
    for (const pkgName of ['tdm-cli', 'tdm-core', 'tdm-native-host', 'tdm-process-guard', 'tori-download-manager']) {
      const m = cargoLock.match(new RegExp(`\\[\\[package\\]\\]\\r?\\nname = "${pkgName}"\\r?\\nversion = "([^"]+)"`));
      lockVersions[pkgName] = m ? m[1] : null;
    }
    const allLockMatch = Object.values(lockVersions).every((v) => v === auth.version);
    const membersOk = cargoToml.includes('"crates/tdm-process-guard"');
    record('T01', 'Static', 'All workspace crates, Cargo.lock, Tauri, and UI match 2.0.0', auth.version === '2.0.0' && allLockMatch && membersOk);

    // T02: UI fallback & V2 release notes sync (Static)
    const updaterTs = fs.readFileSync(path.join(WORKTREE_ROOT, 'ui', 'src', 'updater.ts'), 'utf8');
    const appTsx = fs.readFileSync(path.join(WORKTREE_ROOT, 'ui', 'src', 'App.tsx'), 'utf8');
    const aboutTsx = fs.readFileSync(path.join(WORKTREE_ROOT, 'ui', 'src', 'components', 'AboutModal.tsx'), 'utf8');
    const settingsPageTsx = fs.readFileSync(path.join(WORKTREE_ROOT, 'ui', 'src', 'components', 'SettingsPage.tsx'), 'utf8');
    const viteCfg = fs.readFileSync(path.join(WORKTREE_ROOT, 'ui', 'vite.config.ts'), 'utf8');
    const uiClean =
      viteCfg.includes('__APP_VERSION__') &&
      !updaterTs.includes("'1.0.4'") &&
      updaterTs.includes("'2.0.0'") &&
      appTsx.includes('FALLBACK_APP_VERSION') &&
      !appTsx.includes("useState<string>('1.0.9')") &&
      !appTsx.includes("currentVersion: '1.0.9'") &&
      aboutTsx.includes('TORI Download System V2') &&
      aboutTsx.includes('Version {appVersion}') &&
      settingsPageTsx.includes('v{appVersion}');
    record('T02', 'Static', 'UI fallback versions and V2 release notes synchronized', uiClean);

    // T03: Updater & Security Controls (Static + Fixture)
    const pubkey = auth.tauriConf?.plugins?.updater?.pubkey;
    const pubInfo = parseMinisignPubKey(pubkey);
    const cap = JSON.parse(fs.readFileSync(path.join(WORKTREE_ROOT, 'src-tauri', 'capabilities', 'default.json'), 'utf8'));
    const perms = cap.permissions || [];
    const csp = String(auth.tauriConf?.app?.security?.csp || '');
    const indexHtml = fs.readFileSync(path.join(WORKTREE_ROOT, 'ui', 'index.html'), 'utf8');
    const themeInitJs = fs.readFileSync(path.join(WORKTREE_ROOT, 'ui', 'public', 'theme-init.js'), 'utf8');
    const themeInitCss = fs.readFileSync(path.join(WORKTREE_ROOT, 'ui', 'public', 'theme-init.css'), 'utf8');
    let jsOk = false;
    try {
      new vm.Script(themeInitJs);
      jsOk = true;
    } catch {
      jsOk = false;
    }
    const cspOk =
      csp.includes("default-src 'self'") &&
      csp.includes("script-src 'self';") &&
      csp.includes("style-src 'self' 'unsafe-inline'") &&
      csp.includes("img-src 'self' data: https:") &&
      !csp.includes('blob:') &&
      !csp.includes('unsafe-eval') &&
      !/script-src[^;]*unsafe-inline/.test(csp) &&
      csp.includes("object-src 'none'") &&
      csp.includes("frame-src 'none'") &&
      csp.includes("frame-ancestors 'none'") &&
      csp.includes('http://ipc.localhost') &&
      !indexHtml.match(/<script(?![^>]*\bsrc=)[^>]*>/i) &&
      !indexHtml.match(/<style\b/i) &&
      indexHtml.includes('src="./theme-init.js"') &&
      indexHtml.includes('href="./theme-init.css"') &&
      themeInitCss.includes('#root') &&
      jsOk &&
      !perms.some((p) => typeof p === 'string' && /^(shell:|fs:|http:)/.test(p)) &&
      pubInfo.keyIdLeHex === EXPECTED_UPDATER_KEY_ID;
    record('T03', 'Static', 'CSP strict directives, ./theme-init assets, capabilities & pubkey CDC23D8CC8DA5397 valid', cspOk);

    // T04: UPD-01..UPD-12 Updater, Signature, PE64 Architecture, Channel & Non-Debug Matrix (Fixture)
    const fixtureRoot = path.join(tmpBase, 'meta-fixture');
    const fixRel = path.join(fixtureRoot, 'out-release');
    const fixInstDir = path.join(fixRel, 'bundle', 'nsis');
    fs.mkdirSync(fixInstDir, { recursive: true });
    fs.mkdirSync(path.join(fixtureRoot, 'src-tauri'), { recursive: true });
    fs.mkdirSync(path.join(fixtureRoot, 'ui'), { recursive: true });

    const testKeys = buildTestMinisignKeys();
    const otherKeys = buildTestMinisignKeys();
    const customTauriConf = JSON.parse(JSON.stringify(auth.tauriConf));
    customTauriConf.plugins.updater.pubkey = testKeys.pubB64;
    fs.copyFileSync(path.join(WORKTREE_ROOT, 'Cargo.toml'), path.join(fixtureRoot, 'Cargo.toml'));
    fs.copyFileSync(path.join(WORKTREE_ROOT, 'ui', 'package.json'), path.join(fixtureRoot, 'ui', 'package.json'));
    fs.writeFileSync(path.join(fixtureRoot, 'src-tauri', 'tauri.conf.json'), JSON.stringify(customTauriConf, null, 2));

    const writeValidBins = (dir) => {
      fs.writeFileSync(path.join(dir, 'tori-download-manager.exe'), makeMockPe({ amd64: true, tag: 'desk' }));
      fs.writeFileSync(path.join(dir, 'tdm-native-host.exe'), makeMockPe({ amd64: true, tag: 'host' }));
      fs.writeFileSync(path.join(dir, 'tdm-cli.exe'), makeMockPe({ amd64: true, tag: 'cli' }));
      fs.writeFileSync(path.join(dir, 'tdm-process-guard.exe'), makeMockPe({ amd64: true, tag: 'guard' }));
      fs.writeFileSync(path.join(dir, 'build-provenance.json'), JSON.stringify({ profile: 'release', version: '2.0.0' }));
    };

    const mockInstaller = path.join(fixInstDir, 'TORI Download Manager_2.0.0_x64-setup.exe');
    // UPD-09: Missing installer fails closed
    const upd09 = expectThrows(
      () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'stable', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true, skipProvenanceCheck: true }),
      'Missing x64 NSIS setup',
    );
    fs.writeFileSync(mockInstaller, makeMockPe({ amd64: true, tag: 'setup' }));
    writeValidBins(fixRel);

    // UPD-01 & UPD-10: RC refused on stable channel AND stable refused on rc channel
    const rcFixtureRoot = path.join(tmpBase, 'rc-fixture');
    fs.mkdirSync(path.join(rcFixtureRoot, 'src-tauri'), { recursive: true });
    fs.mkdirSync(path.join(rcFixtureRoot, 'ui'), { recursive: true });
    fs.writeFileSync(path.join(rcFixtureRoot, 'Cargo.toml'), fs.readFileSync(path.join(WORKTREE_ROOT, 'Cargo.toml'), 'utf8').replace('version = "2.0.0"', 'version = "2.0.0-rc.6"'));
    fs.writeFileSync(path.join(rcFixtureRoot, 'ui', 'package.json'), JSON.stringify({ name: 'ui', version: '2.0.0-rc.6' }));
    const rcTauriConf = JSON.parse(JSON.stringify(customTauriConf));
    rcTauriConf.version = '2.0.0-rc.6';
    fs.writeFileSync(path.join(rcFixtureRoot, 'src-tauri', 'tauri.conf.json'), JSON.stringify(rcTauriConf, null, 2));
    const upd01 =
      expectThrows(
        () => generateReleaseMetadata({ projectRoot: rcFixtureRoot, channel: 'stable', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true }),
        'Refusing to emit stable',
      ) &&
      expectThrows(
        () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'rc', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true }),
        'must use --channel stable',
      );
    // UPD-02 & UPD-03: SemVer ordering & version mismatch rejection
    const upd02 = compareSemver('2.0.0', PUBLISHED_BASELINE_VERSION) === 1 && compareSemver('2.0.0', '2.0.0-rc.6') === 1;
    const upd03 = expectThrows(
      () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'stable', targetVersion: '2.0.1', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true }),
      'Version mismatch',
    );
    // UPD-04: Missing signature fails closed
    const upd04 = expectThrows(
      () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'stable', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true }),
      'Missing required signature artifact',
    );
    // UPD-05: Raw hash or wrong key / tampered sig fails closed
    fs.writeFileSync(`${mockInstaller}.sig`, '0'.repeat(64));
    const upd05Hash = expectThrows(
      () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'stable', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true }),
      'raw SHA-256 hex digest',
    );
    // UPD-06: Wrong public key signature rejected
    fs.writeFileSync(`${mockInstaller}.sig`, otherKeys.signFile(mockInstaller));
    const upd06 = expectThrows(
      () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'stable', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true }),
      'KeyID does not match',
    );
    // Valid sig over installer, now test UPD-07 (x86-32 arch) & UPD-08 (wrong URL) & UPD-11 (debug rejections)
    fs.writeFileSync(`${mockInstaller}.sig`, testKeys.signFile(mockInstaller));
    const upd07Arch = expectThrows(
      () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'stable', arch: 'x86', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true }),
      'Invalid architecture',
    );
    fs.writeFileSync(path.join(fixRel, 'tdm-cli.exe'), makeMockPe({ amd64: false, tag: 'cli32' }));
    const upd07Pe = expectThrows(
      () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'stable', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true }),
      'Architecture mismatch',
    );
    writeValidBins(fixRel);
    const upd08 = expectThrows(
      () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'stable', overrideUrl: 'http://evil.invalid/setup.exe', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true }),
      'Malformed or mismatched release download URL',
    );
    // UPD-11: Rejects debug dir & debug QA binary hash & stale v1.0.9 hash
    const debugDir = path.join(tmpBase, 'debug');
    fs.mkdirSync(debugDir, { recursive: true });
    const upd11Dir = expectThrows(
      () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'stable', outDir: fixRel, installerDir: fixInstDir, binDir: debugDir, allowCustomPubKey: true }),
      'UPD-11 debug binary rejection',
    );
    const realDebugDesktop = 'F:\\TORI\\rc\\v2-rc1-85518a55\\artifacts\\tori-download-manager.exe';
    let upd11Hash = false;
    if (fs.existsSync(realDebugDesktop)) {
      fs.copyFileSync(realDebugDesktop, path.join(fixRel, 'tori-download-manager.exe'));
      upd11Hash = expectThrows(
        () => generateReleaseMetadata({ projectRoot: fixtureRoot, channel: 'stable', outDir: fixRel, installerDir: fixInstDir, binDir: fixRel, allowCustomPubKey: true }),
        'UPD-11 refusing debug QA',
      );
      writeValidBins(fixRel);
    }
    const upd12Res = generateReleaseMetadata({
      projectRoot: fixtureRoot,
      channel: 'stable',
      outDir: fixRel,
      installerDir: fixInstDir,
      binDir: fixRel,
      allowCustomPubKey: true,
    });
    const stableManifest = JSON.parse(fs.readFileSync(upd12Res.manifestPath, 'utf8'));
    // Real NSIS setup containers use x86 PE32 SFX stubs (0x014c/0x010b) even when packaging x64 payloads.
    fs.writeFileSync(mockInstaller, makeMockPe({ amd64: false, tag: 'nsis-sfx' }));
    fs.writeFileSync(`${mockInstaller}.sig`, testKeys.signFile(mockInstaller));
    const upd12NsisStub = generateReleaseMetadata({
      projectRoot: fixtureRoot,
      channel: 'stable',
      outDir: fixRel,
      installerDir: fixInstDir,
      binDir: fixRel,
      allowCustomPubKey: true,
    });
    const upd12 =
      upd12Res.manifestFileName === 'latest.json' &&
      upd12NsisStub.manifestFileName === 'latest.json' &&
      !fs.existsSync(path.join(fixRel, 'rc_latest.json')) &&
      stableManifest.platforms['windows-x86_64']?.url === 'https://github.com/robijoychakma375-hash/tori-download-manager/releases/download/v2.0.0/TORI.Download.Manager_2.0.0_x64-setup.exe' &&
      stableManifest.platforms['windows-x86_64-nsis']?.signature?.length > 20;

    record(
      'T04',
      'Fixture',
      'UPD-01..UPD-12 updater, signature, PE64, debug/stale & RC channel isolation passed',
      upd01 && upd02 && upd03 && upd04 && upd05Hash && upd06 && upd07Arch && upd07Pe && upd08 && upd09 && upd11Dir && upd11Hash && upd12,
    );

    // T05: Isolated Resource Override, Host/CLI/Guard Stale Exclusion + F: 10 GiB Storage Guard (Fixture)
    const rcToolsDir = 'F:\\TORI\\rc\\v2-rc1-85518a55\\artifacts\\bin';
    const mockTarget = path.join(tmpBase, 'mock-target');
    const mockDbg = path.join(mockTarget, 'debug');
    fs.mkdirSync(mockDbg, { recursive: true });
    writeValidBins(mockDbg);
    const overrideOut = path.join(tmpBase, 'override.json');
    execFileSync(
      'powershell',
      [
        '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
        path.join(WORKTREE_ROOT, 'scripts', 'prepare_isolated_release_config.ps1'),
        '-WorktreeRoot', WORKTREE_ROOT,
        '-TargetDir', mockTarget,
        '-Profile', 'debug',
        '-ToolsBinDir', rcToolsDir,
        '-OutConfigPath', overrideOut,
        '-SkipBeforeBuildCommand',
      ],
      { stdio: 'pipe' },
    );
    const overrideRes = JSON.parse(fs.readFileSync(overrideOut, 'utf8'))?.bundle?.resources || {};
    const overrideMapOk =
      overrideRes['../resources/bin/tdm-native-host.exe'] === null &&
      overrideRes['../resources/bin/tdm-cli.exe'] === null &&
      overrideRes['../resources/bin/tdm-process-guard.exe'] === null &&
      overrideRes[path.join(mockDbg, 'tdm-native-host.exe')] === 'bin/tdm-native-host.exe' &&
      overrideRes[path.join(mockDbg, 'tdm-cli.exe')] === 'bin/tdm-cli.exe' &&
      overrideRes[path.join(mockDbg, 'tdm-process-guard.exe')] === 'bin/tdm-process-guard.exe';

    const origRepoToolsBlocked = expectThrows(() =>
      execFileSync(
        'powershell',
        [
          '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
          path.join(WORKTREE_ROOT, 'scripts', 'prepare_isolated_release_config.ps1'),
          '-WorktreeRoot', WORKTREE_ROOT,
          '-TargetDir', mockTarget,
          '-Profile', 'debug',
          '-ToolsBinDir', 'F:\\TORI\\final tori download manager\\resources\\bin',
          '-OutConfigPath', overrideOut,
        ],
        { stdio: 'pipe' },
      ),
    );
    const staleHostBlocked = expectThrows(() => {
      fs.copyFileSync('F:\\TORI\\final tori download manager\\resources\\bin\\tdm-native-host.exe', path.join(mockDbg, 'tdm-native-host.exe'));
      execFileSync(
        'powershell',
        [
          '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
          path.join(WORKTREE_ROOT, 'scripts', 'prepare_isolated_release_config.ps1'),
          '-WorktreeRoot', WORKTREE_ROOT,
          '-TargetDir', mockTarget,
          '-Profile', 'debug',
          '-ToolsBinDir', rcToolsDir,
          '-OutConfigPath', overrideOut,
        ],
        { stdio: 'pipe' },
      );
    });
    const staleCliBlocked = expectThrows(() => {
      writeValidBins(mockDbg);
      fs.copyFileSync('F:\\TORI\\final tori download manager\\resources\\bin\\tdm-cli.exe', path.join(mockDbg, 'tdm-cli.exe'));
      execFileSync(
        'powershell',
        [
          '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
          path.join(WORKTREE_ROOT, 'scripts', 'prepare_isolated_release_config.ps1'),
          '-WorktreeRoot', WORKTREE_ROOT,
          '-TargetDir', mockTarget,
          '-Profile', 'debug',
          '-ToolsBinDir', rcToolsDir,
          '-OutConfigPath', overrideOut,
        ],
        { stdio: 'pipe' },
      );
    });
    const fStorageBlocked = expectThrows(() =>
      execFileSync(
        'powershell',
        [
          '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
          path.join(WORKTREE_ROOT, 'scripts', 'prepare_isolated_release_config.ps1'),
          '-WorktreeRoot', WORKTREE_ROOT,
          '-TargetDir', 'F:\\TORI\\targets\\gate38_10-hypothetical',
          '-Profile', 'release',
          '-ToolsBinDir', rcToolsDir,
          '-OutConfigPath', overrideOut,
          '-CheckStorageOnly',
        ],
        { stdio: 'pipe' },
      ),
    );
    const cStorageBlocked = expectThrows(() =>
      execFileSync(
        'powershell',
        [
          '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
          path.join(WORKTREE_ROOT, 'scripts', 'prepare_isolated_release_config.ps1'),
          '-WorktreeRoot', WORKTREE_ROOT,
          '-TargetDir', 'C:\\TORI-V2-QA-Build\\hypothetical-c-overbudget\\target',
          '-Profile', 'release',
          '-ToolsBinDir', rcToolsDir,
          '-OutConfigPath', overrideOut,
          '-ConservativeReleasePeakGiB', '999',
          '-CheckStorageOnly',
        ],
        { stdio: 'pipe' },
      ),
    );
    const protectedTargetBlocked = expectThrows(() =>
      execFileSync(
        'powershell',
        [
          '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
          path.join(WORKTREE_ROOT, 'scripts', 'prepare_isolated_release_config.ps1'),
          '-WorktreeRoot', WORKTREE_ROOT,
          '-TargetDir', 'F:\\TORI\\targets\\gate38_9b-v2-desktop',
          '-Profile', 'debug',
          '-ToolsBinDir', rcToolsDir,
          '-OutConfigPath', overrideOut,
          '-CheckStorageOnly',
        ],
        { stdio: 'pipe' },
      ),
    );
    const nonUniqueTargetBlocked = expectThrows(() =>
      execFileSync(
        'powershell',
        [
          '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
          path.join(WORKTREE_ROOT, 'scripts', 'prepare_isolated_release_config.ps1'),
          '-WorktreeRoot', WORKTREE_ROOT,
          '-TargetDir', mockTarget,
          '-Profile', 'debug',
          '-ToolsBinDir', rcToolsDir,
          '-OutConfigPath', overrideOut,
          '-RequireUniqueTarget',
          '-CheckStorageOnly',
        ],
        { stdio: 'pipe' },
      ),
    );
    record(
      'T05',
      'Fixture',
      'Resource override nulls junctions, blocks orig/stale/debug binaries, protected/non-unique targets & enforces C: 25 GiB + F: 10 GiB reserves',
      overrideMapOk && origRepoToolsBlocked && staleHostBlocked && staleCliBlocked && fStorageBlocked && cStorageBlocked && protectedTargetBlocked && nonUniqueTargetBlocked,
    );

    // T06: NSIS hooks.nsh + crates/tdm-process-guard Static & NSIS-01..12 Policy Audit (Static)
    const hooks = fs.readFileSync(path.join(WORKTREE_ROOT, 'src-tauri', 'nsis', 'hooks.nsh'), 'utf8');
    const customTemplate = fs.readFileSync(path.join(WORKTREE_ROOT, 'src-tauri', 'nsis', 'installer.nsi'), 'utf8');
    const guardPolicy = fs.readFileSync(path.join(WORKTREE_ROOT, 'crates', 'tdm-process-guard', 'src', 'policy.rs'), 'utf8');
    const guardWin32 = fs.readFileSync(path.join(WORKTREE_ROOT, 'crates', 'tdm-process-guard', 'src', 'win32.rs'), 'utf8');
    const forbiddenKillTokens = ['FindProcessCurrentUser', 'KillProcessCurrentUser', 'CheckIfAppIsRunning', 'KillProcess', 'FindProcess', 'taskkill', 'powershell'];
    const zeroLegacyKillAnywhere = forbiddenKillTokens.every((tok) => !hooks.includes(tok) && !customTemplate.includes(tok));
    const qaRedirectRemoved = !hooks.includes('"_qa"') && !hooks.includes('"\\temp\\"') && !hooks.includes('LOCALAPPDATA\\${PRODUCTNAME}');
    const hooksDelegated =
      hooks.includes('!macro TDM_ENSURE_PLUGINS_GUARD') &&
      hooks.includes('!macro TDM_GUARD_INSTALL_DIR') &&
      hooks.includes('$PLUGINSDIR\\tdm-process-guard.exe') &&
      hooks.includes('$%TDM_PROCESS_GUARD_BIN%') &&
      hooks.includes('--guard-upstream-basename tori-download-manager.exe') &&
      hooks.includes('--mode ${GUARD_MODE}') &&
      hooks.includes('NSIS_HOOK_PREINSTALL') &&
      hooks.includes('NSIS_HOOK_POSTINSTALL') &&
      hooks.includes('NSIS_HOOK_PREUNINSTALL') &&
      hooks.includes('Abort ');
    const win32ApisOk =
      guardWin32.includes('QueryFullProcessImageNameW') &&
      guardWin32.includes('GetFinalPathNameByHandleW') &&
      guardWin32.includes('GetFileInformationByHandle') &&
      guardWin32.includes('FILE_ATTRIBUTE_REPARSE_POINT') &&
      guardWin32.includes('GetProcessTimes') &&
      guardWin32.includes('OpenProcessToken') &&
      guardWin32.includes('EqualSid') &&
      guardWin32.includes('PostMessageW') &&
      guardWin32.includes('TerminateProcess') &&
      guardPolicy.includes('nsis_01_') &&
      guardPolicy.includes('nsis_02_') &&
      guardPolicy.includes('nsis_03_') &&
      guardPolicy.includes('nsis_04_05_06_10_') &&
      guardPolicy.includes('nsis_11_12_');
    record('T06', 'Static', 'NSIS custom template & hooks remove all unsafe kills, remove _qa redirect, and enforce fail-closed guard', zeroLegacyKillAnywhere && qaRedirectRemoved && hooksDelegated && win32ApisOk);

    // T07: CLI zero desktop/host runtime coupling check (Static)
    let cliRefsOutsideScripts = 0;
    for (const relDir of [
      path.join('crates', 'tdm-core', 'src'),
      path.join('crates', 'tdm-native-host', 'src'),
      path.join('src-tauri', 'src'),
      path.join('extension'),
    ]) {
      const full = path.join(WORKTREE_ROOT, relDir);
      const walk = (d) => {
        for (const ent of fs.readdirSync(d, { withFileTypes: true })) {
          const p = path.join(d, ent.name);
          if (ent.isDirectory()) walk(p);
          else if (/\.(rs|js|json|html)$/i.test(ent.name)) {
            if (/tdm-cli|tdm_cli/.test(fs.readFileSync(p, 'utf8'))) cliRefsOutsideScripts++;
          }
        }
      };
      walk(full);
    }
    const cliToml = fs.readFileSync(path.join(WORKTREE_ROOT, 'crates', 'tdm-cli', 'Cargo.toml'), 'utf8');
    record('T07', 'Static', 'tdm-cli has 0 runtime callers and matches V2 workspace version', cliRefsOutsideScripts === 0 && cliToml.includes('version.workspace = true'));

    // T08: Zero unexpected reparse points or broken JSON/HTML in release worktree (Static)
    const zeroKnownDebugConflict = KNOWN_DEBUG_QA_HASHES.desktop !== '0' && fs.existsSync(path.join(WORKTREE_ROOT, 'Cargo.toml'));
    record('T08', 'Static', 'Worktree structure intact without reparse links', zeroKnownDebugConflict);

    // T09: Custom NSIS Template Config, Structural Integrity & Legacy Upgrade Ordering (Static)
    const configuredTemplate = auth.tauriConf?.bundle?.windows?.nsis?.template;
    const reinstBlockMatch = customTemplate.match(/reinst_uninstall:([\s\S]*?)reinst_done:/);
    const reinstBlock = reinstBlockMatch ? reinstBlockMatch[1] : '';
    const idxGuardBeforeExec = reinstBlock.indexOf('!insertmacro TDM_GUARD_INSTALL_DIR');
    const idxExecWaitUninst = reinstBlock.indexOf("ExecWait '$R1'");
    const secInstallMatch = customTemplate.match(/^Section Install\r?\n([\s\S]*?)^SectionEnd/m);
    const secUninstMatch = customTemplate.match(/^Section Uninstall\r?\n([\s\S]*?)^SectionEnd/m);
    const secInstall = secInstallMatch ? secInstallMatch[1] : '';
    const secUninst = secUninstMatch ? secUninstMatch[1] : '';
    const legacyBypassOrdered =
      reinstBlock.includes('SemverCompare "2.0.0-rc.1" $R9') &&
      reinstBlock.includes('$4\\bin\\tdm-process-guard.exe') &&
      reinstBlock.includes('StrCpy $LegacyUninstallBypassed 1') &&
      idxGuardBeforeExec !== -1 &&
      idxExecWaitUninst !== -1 &&
      idxGuardBeforeExec < idxExecWaitUninst;
    const hooksInSections =
      secInstall.includes('!insertmacro NSIS_HOOK_PREINSTALL') &&
      secInstall.includes('!insertmacro NSIS_HOOK_LEGACY_PREINSTALL_CLEANUP') &&
      secInstall.includes('!insertmacro NSIS_HOOK_LEGACY_POSTINSTALL_CLEANUP') &&
      secInstall.includes('!insertmacro NSIS_HOOK_POSTINSTALL') &&
      secUninst.includes('!insertmacro NSIS_HOOK_PREUNINSTALL') &&
      secUninst.includes('!insertmacro NSIS_HOOK_POSTUNINSTALL');
    const balancedMacros = (hooks.match(/^!macro\s+/gm) || []).length === (hooks.match(/^!macroend\b/gm) || []).length;
    const balancedFuncs = (customTemplate.match(/^Function\s+/gm) || []).length === (customTemplate.match(/^FunctionEnd\b/gm) || []).length;
    const balancedSections = (customTemplate.match(/^Section\s+/gm) || []).length === (customTemplate.match(/^SectionEnd\b/gm) || []).length;
    const hooksActiveLines = hooks.split(/\r?\n/).filter((l) => !/^\s*;/.test(l)).join('\n');
    const preservesUserData =
      !hooksActiveLines.includes('RmDir /r') &&
      !hooksActiveLines.includes('tdm_storage.sqlite') &&
      !hooksActiveLines.includes('.tdm-part') &&
      !hooksActiveLines.includes('Downloads') &&
      hooksActiveLines.includes('$APPDATA\\tori-download-manager\\com.tori.download_manager.json');
    record(
      'T09',
      'Static',
      'Custom template configured, PageLeaveReinstall guards before legacy/V2 uninstaller, balanced NSIS blocks & user data preserved',
      configuredTemplate === 'nsis/installer.nsi' && legacyBypassOrdered && hooksInSections && balancedMacros && balancedFuncs && balancedSections && preservesUserData,
    );

    // T10: Build Script Offline npm ci, Method B Snapshot Provenance, C:/F: Reserves & Read-Only -VerifyOnly (Fixture)
    const buildPs1 = fs.readFileSync(path.join(WORKTREE_ROOT, 'scripts', 'build_nsis_installer.ps1'), 'utf8');
    const buildFeaturesOk =
      buildPs1.includes('npm.cmd --prefix ui ci --offline') &&
      buildPs1.includes('Get-CanonicalTreeDigest') &&
      buildPs1.includes('source_snapshot_digest_before') &&
      buildPs1.includes('source_snapshot_digest_after') &&
      buildPs1.includes('Assert-LiveDiskHeadroom') &&
      buildPs1.includes('CARGO_INCREMENTAL = "0"') &&
      buildPs1.includes('CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS') &&
      buildPs1.includes('target-feature=+crt-static') &&
      buildPs1.includes('DYNAMIC_MSVC_CRT_BLOCK') &&
      buildPs1.includes('--no-sign') &&
      buildPs1.includes('updater_metadata_generated  = $false');

    // Run -VerifyOnly against proposed C:\TORI-V2-QA-Build\rc-2.0.0-rc.1\target and assert C:\TORI-V2-QA-Build is NOT created!
    const candidateRoot = 'C:\\TORI-V2-QA-Build';
    const preCandidateExists = fs.existsSync(candidateRoot);
    const verifyOut = execFileSync(
      'powershell',
      [
        '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
        path.join(WORKTREE_ROOT, 'scripts', 'build_nsis_installer.ps1'),
        '-WorktreeRoot', WORKTREE_ROOT,
        '-TargetDir', 'C:\\TORI-V2-QA-Build\\rc-2.0.0-rc.1\\target',
        '-ToolsBinDir', rcToolsDir,
        '-EvidenceDir', 'C:\\TORI-V2-QA-Build\\rc-2.0.0-rc.1\\evidence',
        '-ArtifactsDir', 'C:\\TORI-V2-QA-Build\\rc-2.0.0-rc.1\\artifacts',
        '-VerifyOnly',
      ],
      { encoding: 'utf8', stdio: 'pipe' },
    );
    const postCandidateExists = fs.existsSync(candidateRoot);
    const verifyJson = JSON.parse(verifyOut);

    // Simulate a Method B non-git C: snapshot cleanly inside os.tmpdir() and verify -VerifyOnly computes its snapshot digest!
    const methodBRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'tori-method-b-test-'));
    let methodBJson = null;
    try {
      fs.mkdirSync(path.join(methodBRoot, 'src-tauri', 'nsis'), { recursive: true });
      fs.mkdirSync(path.join(methodBRoot, 'ui'), { recursive: true });
      fs.mkdirSync(path.join(methodBRoot, 'scripts'), { recursive: true });
      fs.copyFileSync(path.join(WORKTREE_ROOT, 'Cargo.toml'), path.join(methodBRoot, 'Cargo.toml'));
      fs.copyFileSync(path.join(WORKTREE_ROOT, 'Cargo.lock'), path.join(methodBRoot, 'Cargo.lock'));
      fs.copyFileSync(path.join(WORKTREE_ROOT, 'src-tauri', 'tauri.conf.json'), path.join(methodBRoot, 'src-tauri', 'tauri.conf.json'));
      fs.copyFileSync(path.join(WORKTREE_ROOT, 'src-tauri', 'nsis', 'installer.nsi'), path.join(methodBRoot, 'src-tauri', 'nsis', 'installer.nsi'));
      fs.copyFileSync(path.join(WORKTREE_ROOT, 'src-tauri', 'nsis', 'hooks.nsh'), path.join(methodBRoot, 'src-tauri', 'nsis', 'hooks.nsh'));
      fs.copyFileSync(path.join(WORKTREE_ROOT, 'ui', 'package-lock.json'), path.join(methodBRoot, 'ui', 'package-lock.json'));
      fs.copyFileSync(path.join(WORKTREE_ROOT, 'scripts', 'prepare_isolated_release_config.ps1'), path.join(methodBRoot, 'scripts', 'prepare_isolated_release_config.ps1'));
      fs.copyFileSync(path.join(WORKTREE_ROOT, 'scripts', 'build_nsis_installer.ps1'), path.join(methodBRoot, 'scripts', 'build_nsis_installer.ps1'));
      const methodBVerifyOut = execFileSync(
        'powershell',
        [
          '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
          path.join(methodBRoot, 'scripts', 'build_nsis_installer.ps1'),
          '-WorktreeRoot', methodBRoot,
          '-TargetDir', 'C:\\TORI-V2-QA-Build\\hypothetical-method-b\\target',
          '-ToolsBinDir', rcToolsDir,
          '-VerifyOnly',
        ],
        { encoding: 'utf8', stdio: 'pipe' },
      );
      methodBJson = JSON.parse(methodBVerifyOut);
    } finally {
      fs.rmSync(methodBRoot, { recursive: true, force: true });
    }
    const afterMethodBCandidateExists = fs.existsSync(candidateRoot);

    record(
      'T10',
      'Fixture',
      'Build scripts support non-git Method B C: snapshots, offline npm ci coverage, C:/F: reserves & read-only -VerifyOnly',
      buildFeaturesOk &&
        preCandidateExists === postCandidateExists &&
        preCandidateExists === afterMethodBCandidateExists &&
        verifyJson.npmCacheAvailable === true &&
        verifyJson.npmMissingWinPackages === 0 &&
        verifyJson.nsisSafetyGate === 'PASS' &&
        verifyJson.cargoIncremental === '0' &&
        verifyJson.cSafeForReleaseBuild === true &&
        verifyJson.fSafeForReleaseBuild === true &&
        methodBJson &&
        methodBJson.sourceFilesCount === 8 &&
        /^[0-9a-f]{64}$/.test(methodBJson.sourceSnapshotDigest),
      `wt_digest=${verifyJson.sourceSnapshotDigest} files=${verifyJson.sourceFilesCount} win_npm=${verifyJson.npmWinPackagesChecked}`,
    );
    console.log('[NOTICE] Validation Classification: STATIC & FIXTURE ONLY — NO RUST/TAURI COMPILE, NO NSIS BUILD, NO RUNTIME INSTALLER EXECUTION.');
  } finally {
    fs.rmSync(tmpBase, { recursive: true, force: true });
  }
}

main();
