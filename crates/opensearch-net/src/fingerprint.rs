/// Anti-fingerprinting security levels modeled after Tor Browser's Security Slider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecurityLevel {
    /// WebRTC relay-only, spoofed hardwareConcurrency/deviceMemory, disabled getBattery, Canvas noise.
    Standard,
    /// Standard + hides the graphics card and changes computed sound. Websites keep working.
    Safer,
    /// Safer + runs scripts without compiling them, because the compiler is a common way in for
    /// attacks on browsers. Websites keep working, and heavy ones are slower.
    Safest,
    /// No scripts at all: the browser fetches pages itself and shows their text.
    TextOnly,
}

impl SecurityLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Safer => "Safer",
            Self::Safest => "Safest",
            Self::TextOnly => "Text only",
        }
    }
}

/// Standardized anti-fingerprinting configuration and preload hardening script.
pub struct FingerprintShield;

impl FingerprintShield {
    /// Uniform `User-Agent` shared by all OpenSearch browser & crawler sessions.
    pub const STANDARD_USER_AGENT: &'static str =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) OpenSearch/0.1";

    /// Uniform `Accept-Language` header.
    pub const STANDARD_ACCEPT_LANGUAGE: &'static str = "en-US,en;q=0.9";

    /// Generates a pre-document JavaScript hardening script for `Standard` level.
    pub fn preload_hardening_js(session_seed: u32) -> String {
        Self::preload_hardening_js_with_level(session_seed, SecurityLevel::Standard)
    }

    /// Generates a pre-document JavaScript hardening script tailored to `level`.
    pub fn preload_hardening_js_with_level(session_seed: u32, level: SecurityLevel) -> String {
        let extra_safer = if level != SecurityLevel::Standard {
            r#"
  // Websites draw and play as usual, but do not learn which graphics card and sound system do it.
  const VENDOR = 37445, RENDERER = 37446;
  for (const name of ['WebGLRenderingContext', 'WebGL2RenderingContext']) {
    const proto = window[name]?.prototype;
    if (!proto) continue;
    const getParameter = proto.getParameter;
    proto.getParameter = function(what) {
      const value = getParameter.apply(this, arguments);
      if (value !== null && what === VENDOR) return 'Google Inc. (Intel)';
      if (value !== null && what === RENDERER) {
        return 'ANGLE (Intel, Intel(R) UHD Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)';
      }
      return value;
    };
  }
  // Sound computed out of hearing serves to tell computers apart, so it gets a little noise.
  const changed = new WeakSet();
  const change = (buffer) => {
    if (!buffer || changed.has(buffer)) return buffer;
    changed.add(buffer);
    for (let channel = 0; channel < buffer.numberOfChannels; channel++) {
      const samples = buffer.getChannelData(channel);
      for (let i = 0; i < samples.length; i += 97) samples[i] += noise;
    }
    return buffer;
  };
  if (typeof OfflineAudioContext !== 'undefined') {
    const render = OfflineAudioContext.prototype.startRendering;
    OfflineAudioContext.prototype.startRendering = function() {
      return render.apply(this, arguments).then(change);
    };
    const Original = OfflineAudioContext;
    window.OfflineAudioContext = new Proxy(Original, {
      construct(target, args, self) {
        const context = Reflect.construct(target, args, self);
        context.addEventListener('complete', (event) => change(event.renderedBuffer));
        return context;
      }
    });
  }
"#
        } else {
            ""
        };

        format!(
            r#"(() => {{
  'use strict';
  const defineConst = (obj, prop, val) => {{
    try {{ Object.defineProperty(obj, prop, {{ get: () => val, configurable: false }}); }} catch (_) {{}}
  }};
  defineConst(navigator, 'hardwareConcurrency', 4);
  defineConst(navigator, 'deviceMemory', 8);
  defineConst(navigator, 'doNotTrack', '1');
  if ('getBattery' in navigator) {{
    navigator.getBattery = () => Promise.reject(new DOMException('Disabled', 'NotAllowedError'));
  }}
  if (typeof RTCPeerConnection !== 'undefined') {{
    const OrigRTC = RTCPeerConnection;
    window.RTCPeerConnection = new Proxy(OrigRTC, {{
      construct(target, [cfg, ...rest], self) {{
        const safeCfg = Object.assign({{}}, cfg, {{ iceTransportPolicy: 'relay' }});
        return Reflect.construct(target, [safeCfg, ...rest], self);
      }}
    }});
  }}
  const origToDataURL = HTMLCanvasElement.prototype.toDataURL;
  const drawnIn2d = new WeakSet();
  const getCtx = HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function(type, ...rest) {{
    const ctx = getCtx.call(this, type, ...rest);
    if (ctx && type === '2d') drawnIn2d.add(this);
    return ctx;
  }};
  HTMLCanvasElement.prototype.toDataURL = function(...args) {{
    // Asking an unused or WebGL canvas for a 2D context would change it.
    const ctx = drawnIn2d.has(this) ? getCtx.call(this, '2d') : null;
    if (ctx && this.width > 0 && this.height > 0) {{
      try {{
        const img = ctx.getImageData(0, 0, 1, 1);
        img.data[0] = (img.data[0] ^ ({session_seed} & 1)) & 0xFF;
        ctx.putImageData(img, 0, 0);
      }} catch (_) {{}}
    }}
    return origToDataURL.apply(this, args);
  }};
  // Small changes that differ in every session. The time zone is left alone: hiding its name but
  // not its offset stood out, and made calendars show the wrong hours.
  const eps = (({session_seed} % 7) + 1) * 0.0001;
  const noise = eps * 0.001;
  if (typeof Element !== 'undefined') {{
    const origRect = Element.prototype.getBoundingClientRect;
    Element.prototype.getBoundingClientRect = function() {{
      const r = origRect.apply(this, arguments);
      return new DOMRect(r.x + eps, r.y + eps, r.width + eps, r.height + eps);
    }};
  }}
  if (typeof CanvasRenderingContext2D !== 'undefined') {{
    const origMeasure = CanvasRenderingContext2D.prototype.measureText;
    CanvasRenderingContext2D.prototype.measureText = function(txt) {{
      const m = origMeasure.apply(this, arguments);
      try {{ Object.defineProperty(m, 'width', {{ value: m.width + eps }}); }} catch (_) {{}}
      return m;
    }};
  }}
  // Windows a page opens by itself are blocked; ones the user clicked for open as tabs.
  const openWindow = window.open;
  window.open = function(...args) {{
    return navigator.userActivation?.isActive ? openWindow.apply(this, args) : null;
  }};
  const hideAds = () => {{
    if (document.getElementById('opensearch-adblock-style')) return;
    const style = document.createElement('style');
    style.id = 'opensearch-adblock-style';
    style.textContent = [
      'ins.adsbygoogle',
      '[data-ad-slot]',
      '[data-google-query-id]',
      '[id^="google_ads_"]',
      '[id^="div-gpt-ad"]',
      'iframe[src*="doubleclick.net"]',
      'iframe[src*="googlesyndication.com"]',
      '.adsbygoogle',
      '.ad-banner',
      '.ad-container'
    ].join(',') + ' {{ display: none !important; visibility: hidden !important; }}';
    (document.head || document.documentElement)?.appendChild(style);
  }};
  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', hideAds, {{ once: true }});
  }} else {{
    hideAds();
  }}{extra_safer}
}})();"#
        )
    }
}
