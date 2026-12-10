(function () {
  var bg = '#0a0710';
  try {
    document.documentElement.style.backgroundColor = bg;
    if (document.body) {
      document.body.style.backgroundColor = bg;
    }

    // One-time silent migration: strip obsolete multi-theme/accent preferences
    // while preserving all user download and engine settings.
    var raw = localStorage.getItem('tori_settings_v2');
    if (raw) {
      var parsed = JSON.parse(raw);
      if (parsed && typeof parsed === 'object') {
        var changed = false;
        if ('theme' in parsed) {
          delete parsed.theme;
          changed = true;
        }
        if ('accent' in parsed) {
          delete parsed.accent;
          changed = true;
        }
        if ('motion' in parsed) {
          if (parsed.motion === true && parsed.lowResourceMode === undefined) {
            parsed.lowResourceMode = true;
          }
          delete parsed.motion;
          changed = true;
        }
        if (changed) {
          localStorage.setItem('tori_settings_v2', JSON.stringify(parsed));
        }
        if (parsed.lowResourceMode === true) {
          document.documentElement.classList.add('lite');
        }
        if (parsed.compactRows === true) {
          document.documentElement.classList.add('compact');
        }
      }
    }
  } catch {
    document.documentElement.style.backgroundColor = bg;
  }
})();
