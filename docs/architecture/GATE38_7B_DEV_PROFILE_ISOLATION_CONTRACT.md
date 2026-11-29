# GATE 38.7B — DEV PROFILE ISOLATION CONTRACT

**Document Identifier:** ARCH-38.7B-01  
**Category:** Architecture Specification  
**Module:** `crates/tdm-core/src/v2/isolation.rs` & `src-tauri/src/isolation.rs`  
**Status:** Canonical & Implemented  

---

## 1. Scope and Objective

This specification establishes the strict boundary conditions governing development, testing, and automated QA execution of TORI Download Manager desktop instances alongside installed production instances on Windows.

Prior to Gate 38.7B, running a development build of TORI while production TORI v1.0.9 was open caused single-instance Named Pipe collision, leading the development instance to forward `show_window` to production and immediately exit. This contract guarantees 100% deterministic isolation across all operating system resources: Named Pipes, Win32 Mutexes, WebView2 profile directories, SQLite databases, and download targets.

---

## 2. Configuration Model (`IsolationConfig`)

The isolation state is represented by the `IsolationConfig` struct in `tdm_core::v2::isolation`:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolationConfig {
    pub is_isolated: bool,
    pub profile_id: Option<String>,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub webview2_dir: PathBuf,
    pub downloads_dir: PathBuf,
    pub ipc_pipe_name: String,
    pub app_identifier: String,
    pub server_port: u16,
}
```

### 2.1 Default Production Mode (Unset Environment)
When no override environment variables are present:
- `is_isolated`: `false`
- `profile_id`: `None`
- `data_dir`: `%APPDATA%\tori-download-manager`
- `db_path`: `%APPDATA%\tori-download-manager\tdm_storage.sqlite`
- `webview2_dir`: `%APPDATA%\tori-download-manager\EBWebView`
- `downloads_dir`: `%USERPROFILE%\Downloads`
- `ipc_pipe_name`: `\\.\pipe\tori-download-manager-ipc`
- `app_identifier`: `com.tori.downloadmanager`
- `server_port`: `6809`

### 2.2 Isolated QA Profile Mode (`TORI_QA_PROFILE={id}`)
When `TORI_QA_PROFILE` is set to an identifier (e.g. `gate38_7b`):
- `is_isolated`: `true`
- `profile_id`: `Some("gate38_7b")`
- `data_dir`: Defaults to `%LOCALAPPDATA%\tori-download-manager\profiles\gate38_7b` (or explicit `TORI_DATA_DIR`)
- `db_path`: `{data_dir}\tdm_storage.sqlite`
- `webview2_dir`: `{data_dir}\webview2` (or explicit `WEBVIEW2_USER_DATA_FOLDER`)
- `downloads_dir`: `{data_dir}\downloads` (or explicit `TORI_DOWNLOADS_DIR`)
- `ipc_pipe_name`: `\\.\pipe\tori-qa-gate38_7b-ipc`
- `app_identifier`: `com.tori.downloadmanager.qa.gate38_7b`
- `server_port`: `6810` (or explicit `TORI_SERVER_PORT`)

---

## 3. Fail-Closed Safety Invariants

To eliminate accidental contamination of production files, `IsolationConfig::resolve()` executes strict fail-closed boundary assertions before returning:

1. **`assert_not_production_data_dir(dir)`**: Fails with `IsolationError::ProductionConflict` if canonicalized path equals `%APPDATA%\tori-download-manager` or resolves to it via symbolic links or directory junctions.
2. **`assert_not_production_db(db)`**: Fails with `IsolationError::ProductionConflict` if canonicalized path equals `%APPDATA%\tori-download-manager\tdm_storage.sqlite`.
3. **`assert_not_production_webview2(wv)`**: Fails with `IsolationError::ProductionConflict` if path points inside production data directory.
4. **`assert_not_production_downloads(dl)`**: Fails if QA download directory matches `%USERPROFILE%\Downloads`.
5. **`validate_profile_id(id)`**: Profile identifiers are strictly validated against `^[a-zA-Z0-9_\-]{1,32}$`. Any character outside this set, path traversal sequences (`..`), or strings longer than 32 characters immediately fail with `IsolationError::InvalidProfileName`.

---

## 4. Derived Operating System Identifiers

Windows desktop identity primitives derive directly from `app_identifier`:

| Primitive | Production Value | QA Value (`gate38_7b`) |
|:---|:---|:---|
| **Named Pipe** | `\\.\pipe\tori-download-manager-ipc` | `\\.\pipe\tori-qa-gate38_7b-ipc` |
| **Tauri App ID** | `com.tori.downloadmanager` | `com.tori.downloadmanager.qa.gate38_7b` |
| **Single-Instance Mutex** | `com.tori.downloadmanager-sim` | `com.tori.downloadmanager.qa.gate38_7b-sim` |
| **Single-Instance Window**| `com.tori.downloadmanager-siw` | `com.tori.downloadmanager.qa.gate38_7b-siw` |
| **HTTP API Port** | `6809` | `6810` |

---

## 5. Verification Evidence

The contract is formally validated by `crates/tdm-core/tests/gate38_7b_isolation_tests.rs`:
- **ISO-01:** Default production paths preserved.
- **ISO-02:** QA data path isolated.
- **ISO-03:** QA SQLite path isolated.
- **ISO-04:** QA WebView2 profile isolated.
- **ISO-05:** QA Named Pipe identity distinct.
- **ISO-06:** QA single-instance identity distinct.
- **ISO-07:** QA launch never forwards to production.
- **ISO-08:** QA downloads remain inside synthetic directory.
- **ISO-09:** QA local API port does not conflict.
- **ISO-10:** Setting QA data dir to production fails closed.
- **ISO-11:** Path traversal profile name fails closed.
- **ISO-12:** Chrome Native Messaging registry untouched.
- **ISO-13:** Two instances of the same QA profile enforce single-instance.
- **ISO-14:** QA shutdown leaves production pipe intact.
- **ISO-15:** Production and QA instances coexist concurrently.
