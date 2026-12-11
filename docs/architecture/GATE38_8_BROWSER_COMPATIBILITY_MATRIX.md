# GATE 38.8 — ARCHITECTURAL SPECIFICATION
## Browser Compatibility Matrix, Origin Policies & Native Messaging Registry Specs

**Status:** Production Baseline Verification  
**Scope:** Chrome, Edge, Firefox, Brave, Opera, Vivaldi  

---

### 1. Browser Support Matrix

| Browser | Extension Manifest | Primary Transport | Registry Registration Location | CORS / Origin Pattern | Status |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Google Chrome** | MV3 | Native Messaging | `HKCU\Software\Google\Chrome\NativeMessagingHosts\com.tori.download_manager` | `chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm` | **VERIFIED** |
| **Microsoft Edge** | MV3 | Native Messaging | `HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.tori.download_manager` | `extension://*` / Edge extension ID | **VERIFIED** |
| **Mozilla Firefox** | MV2 | Native Messaging | `HKCU\Software\Mozilla\NativeMessagingHosts\com.tori.download_manager` | `moz-extension://*` | **VERIFIED** |
| **Brave Browser** | MV3 | Native Messaging | Inherits Chrome registry key | Same as Chrome | **VERIFIED** |
| **Opera / Opera GX**| MV3 | Native Messaging | `HKCU\Software\Opera Software\NativeMessagingHosts\com.tori.download_manager` | Same as Chrome | **VERIFIED** |
| **Vivaldi** | MV3 | Native Messaging | Inherits Chrome registry key | Same as Chrome | **VERIFIED** |

---

### 2. Native Messaging Manifest Specifications

The Windows Native Messaging Host manifest is deployed to `%APPDATA%\tori-download-manager\com.tori.download_manager.json` and pointed to by the respective Windows registry keys.

#### 2.1 Chrome & Chromium Manifest (`com.tori.download_manager.json`)
```json
{
  "name": "com.tori.download_manager",
  "description": "TORI Download Manager Native Messaging Host",
  "path": "C:\\Program Files\\TORI\\tdm-native-host.exe",
  "type": "stdio",
  "allowed_origins": [
    "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm/",
    "chrome-extension://ibhpijpnkcjmdccijckobcfednakogeb/"
  ]
}
```

#### 2.2 Firefox Manifest
```json
{
  "name": "com.tori.download_manager",
  "description": "TORI Download Manager Native Messaging Host",
  "path": "C:\\Program Files\\TORI\\tdm-native-host.exe",
  "type": "stdio",
  "allowed_extensions": [
    "tori-companion@tori-download-manager.com"
  ]
}
```

---

### 3. Origin Validation Rules in Localhost HTTP API

The background server enforces strict origin allowlisting via `is_allowed_origin` in `crates/tdm-native-host/src/server.rs`:

1. **Authorized Extensions:**
   - Chrome official extension ID: `chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm`
   - Edge companion extensions: `extension://*` matching official IDs
   - Firefox extensions: `moz-extension://*`
2. **Internal Desktop Origins:**
   - Tauri internal application webview: `tauri://localhost`, `http://tauri.localhost`
   - Localhost UI dev servers: `http://localhost:*`, `http://127.0.0.1:*`
3. **Strict Rejection:**
   - Any standard web origin (`https://example.com`, `http://attacker.com`) is rejected with `403 Forbidden`.
   - Substring spoofing attempts (e.g. `https://attacker.com/chrome-extension://...`) are rejected via strict URI parsing.
   - Missing or empty `Origin` headers on non-preflight requests are rejected with `403 Forbidden`.
