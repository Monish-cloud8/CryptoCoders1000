//! The ProofCheck engine: a hidden child webview driven over real pages.
//!
//! The same mechanics as the dock browser — a Tauri child webview, `eval` to
//! act, `eval_with_callback` to read one JSON string back — plus an
//! initialization script that instruments the page *before its own scripts
//! run*: console errors, uncaught exceptions, failed fetch/XHR calls and
//! failed resource loads are buffered from the first byte of every page.
//!
//! Every check either measures the live page or drives a real interaction
//! and observes what happened. There is no model in this loop and nothing is
//! recorded that was not captured. The page is never granted FlagForge AI's
//! IPC; everything it answers is parsed defensively and bounded, exactly as
//! `browser.rs` treats the design picker.
//!
//! What this engine cannot capture, it does not fake: there are no
//! screenshots (a child webview offers no capture API) and no CDP-level
//! network log — network evidence comes from the in-page hooks and from
//! same-origin fetch probes with real HTTP statuses.

use super::{
    AgentState, Category, Confidence, FindingStatus, ProofCheckEvidence, ProofCheckFinding,
    ProofCheckRunRecord, ProofCheckRunStatus, Severity, TesterRole, MAX_EVIDENCE_CHARS,
    MAX_EVIDENCE_PER_FINDING, MAX_FINDINGS, MAX_TESTED_PATHS,
};
use crate::store::now_millis;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::mpsc;
use std::time::Duration;
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl};

/// ProofCheck's own webview. Separate from the dock browser so a run never
/// steals the page the user is looking at.
pub const WEBVIEW_LABEL: &str = "proofstack-proofcheck";

const NAV_TIMEOUT_MS: u64 = 20_000;
const EVAL_TIMEOUT: Duration = Duration::from_millis(5_000);
/// After `readyState` completes, this much settle time for SPA rendering.
const SETTLE_MS: u64 = 700;
const INTERACTION_WAIT_MS: u64 = 700;
const MAX_CLICKS_PER_PAGE: usize = 8;
const MAX_LINK_CHECKS: usize = 120;
/// Pages revisited per non-desktop viewport. Responsive coverage is honest
/// about being a sample.
const RESPONSIVE_PAGE_SAMPLE: usize = 4;

/// Realistic viewport classes. Logical pixels, matching common hardware.
const VIEWPORTS: [(&str, f64, f64); 2] = [("tablet", 768.0, 1024.0), ("mobile", 375.0, 812.0)];
const DESKTOP: (f64, f64) = (1280.0, 800.0);

/// Per-run credentials. Live in this struct on the engine thread and nowhere
/// else; dropped when the run ends.
pub struct Credentials {
    pub username: String,
    pub password: String,
}

/// What the engine needs from `lib.rs`: persistence with its event emit, and
/// the cancel flag. Both are closures so this module never touches the
/// workspace file itself.
pub struct EngineHost<'a> {
    pub save: &'a (dyn Fn(&ProofCheckRunRecord) + Send + Sync),
    pub cancelled: &'a (dyn Fn() -> bool + Send + Sync),
}

/// Installed before any page script runs, on every navigation. Buffers are
/// capped so a pathological page cannot grow memory without bound.
const INSTRUMENT: &str = r#"(function () {
  if (window.__pc) return;
  var pc = window.__pc = { console: [], errors: [], net: [], mutations: 0 };
  function push(buf, item) { if (buf.length < 200) buf.push(item); }
  ['error', 'warn'].forEach(function (level) {
    var orig = console[level];
    console[level] = function () {
      try {
        push(pc.console, {
          level: level,
          text: Array.prototype.slice.call(arguments).map(String).join(' ').slice(0, 500)
        });
      } catch (e) {}
      return orig.apply(console, arguments);
    };
  });
  window.addEventListener('error', function (e) {
    var target = e && e.target;
    if (target && target !== window && (target.src || target.href)) {
      push(pc.net, { url: String(target.src || target.href).slice(0, 300), status: 0, kind: 'resource' });
    } else {
      push(pc.errors, { text: String((e && e.message) || e).slice(0, 500) });
    }
  }, true);
  window.addEventListener('unhandledrejection', function (e) {
    push(pc.errors, { text: ('Unhandled rejection: ' + String(e && e.reason)).slice(0, 500) });
  });
  var origFetch = window.fetch;
  if (origFetch) {
    window.fetch = function (input) {
      var url = String((input && input.url) || input).slice(0, 300);
      return origFetch.apply(this, arguments).then(function (res) {
        if (!res.ok) push(pc.net, { url: url, status: res.status, kind: 'fetch' });
        return res;
      }, function (err) {
        push(pc.net, { url: url, status: -1, kind: 'fetch' });
        throw err;
      });
    };
  }
  var proto = window.XMLHttpRequest && window.XMLHttpRequest.prototype;
  if (proto) {
    var open = proto.open, send = proto.send;
    proto.open = function (method, url) { this.__pcUrl = String(url).slice(0, 300); return open.apply(this, arguments); };
    proto.send = function () {
      var xhr = this;
      xhr.addEventListener('loadend', function () {
        if (xhr.status === 0 || xhr.status >= 400) {
          push(pc.net, { url: xhr.__pcUrl || '', status: xhr.status, kind: 'xhr' });
        }
      });
      return send.apply(this, arguments);
    };
  }
  try {
    new MutationObserver(function (list) { pc.mutations += list.length; })
      .observe(document.documentElement, { childList: true, subtree: true, attributes: true });
  } catch (e) {}
})();"#;

/// The per-page audit. Read-only: geometry, accessibility attributes,
/// inventories and the performance entries the browser actually recorded.
/// Returns one JSON string; every list is capped in the page.
const AUDIT: &str = r##"(function () {
  function sel(el) {
    if (!el || el.nodeType !== 1) return '';
    if (el.id) return '#' + el.id;
    var parts = [], node = el;
    while (node && node.nodeType === 1 && parts.length < 5) {
      var part = node.tagName.toLowerCase();
      if (node.classList && node.classList.length) part += '.' + node.classList[0];
      parts.unshift(part);
      if (node.id) { parts[0] = '#' + node.id; break; }
      node = node.parentElement;
    }
    return parts.join('>');
  }
  function visible(el) {
    var r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return false;
    var s = getComputedStyle(el);
    return s.display !== 'none' && s.visibility !== 'hidden' && s.opacity !== '0';
  }
  function accessibleName(el) {
    return (el.getAttribute('aria-label') || el.getAttribute('title') ||
      (el.labels && el.labels.length ? el.labels[0].textContent : '') ||
      (el.getAttribute('aria-labelledby') ? 'ref' : '') ||
      (el.placeholder || '') || (el.innerText || el.value || '')).trim();
  }
  function luminance(rgb) {
    var m = rgb.match(/rgba?\(([\d.]+)[, ]+([\d.]+)[, ]+([\d.]+)(?:[, ]+([\d.]+))?\)/);
    if (!m) return null;
    if (m[4] !== undefined && parseFloat(m[4]) < 1) return null;
    var chan = [m[1], m[2], m[3]].map(function (v) {
      v = parseFloat(v) / 255;
      return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
    });
    return 0.2126 * chan[0] + 0.7152 * chan[1] + 0.0722 * chan[2];
  }
  function solidBackground(el) {
    var node = el;
    while (node && node.nodeType === 1) {
      var bg = getComputedStyle(node).backgroundColor;
      var lum = luminance(bg);
      if (lum !== null) return lum;
      node = node.parentElement;
    }
    return null;
  }

  var doc = document, out = {};
  out.url = location.href;
  out.path = location.pathname;
  out.title = (doc.title || '').slice(0, 200);
  out.bodyChildren = doc.body ? doc.body.children.length : 0;
  out.textLength = doc.body ? (doc.body.innerText || '').trim().length : 0;
  out.lang = !!(doc.documentElement.getAttribute('lang') || '').trim();
  out.viewportMeta = !!doc.querySelector('meta[name="viewport"]');
  out.passwordField = !!doc.querySelector('input[type=password]');

  out.links = [];
  var anchors = doc.querySelectorAll('a[href]');
  for (var i = 0; i < anchors.length && out.links.length < 200; i++) {
    var a = anchors[i];
    var href = a.href;
    if (!href || href.indexOf('javascript:') === 0) continue;
    out.links.push({ href: String(href).slice(0, 500), nav: !!a.closest('nav,header') });
  }

  var docEl = doc.documentElement;
  out.overflowX = docEl.scrollWidth > window.innerWidth + 1;
  out.overflowWorst = '';
  if (out.overflowX && doc.body) {
    var widest = null, widestRight = window.innerWidth;
    var all = doc.body.querySelectorAll('*');
    for (var j = 0; j < all.length && j < 1500; j++) {
      var r = all[j].getBoundingClientRect();
      if (r.right > widestRight + 1 && r.width > 24) { widest = all[j]; widestRight = r.right; }
    }
    if (widest) out.overflowWorst = sel(widest) + ' (' + Math.round(widestRight - window.innerWidth) + 'px past viewport)';
  }

  out.clipped = [];
  var textish = doc.querySelectorAll('h1,h2,h3,button,a,label,p,li,td,span');
  for (var k = 0; k < textish.length && out.clipped.length < 5; k++) {
    var el = textish[k];
    if (!visible(el)) continue;
    var style = getComputedStyle(el);
    if (style.overflow !== 'hidden' && style.overflowX !== 'hidden') continue;
    if (style.textOverflow === 'ellipsis' || style.webkitLineClamp !== 'none') continue;
    if (el.scrollWidth > el.clientWidth + 4 && (el.innerText || '').trim().length > 2) {
      out.clipped.push(sel(el));
    }
  }

  out.brokenImages = [];
  var imgs = doc.querySelectorAll('img');
  for (var m = 0; m < imgs.length && out.brokenImages.length < 10; m++) {
    if (imgs[m].complete && imgs[m].naturalWidth === 0 && imgs[m].src) {
      out.brokenImages.push(String(imgs[m].src).slice(0, 300));
    }
  }

  out.overlaps = [];
  var controls = doc.querySelectorAll('button,a[href],input,select,textarea');
  for (var n = 0; n < controls.length && n < 40 && out.overlaps.length < 5; n++) {
    var control = controls[n];
    if (!visible(control)) continue;
    var box = control.getBoundingClientRect();
    if (box.top < 0 || box.top > window.innerHeight) continue;
    var hit = doc.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
    if (hit && hit !== control && !control.contains(hit) && !hit.contains(control) &&
        hit !== doc.body && hit !== docEl) {
      out.overlaps.push(sel(control) + ' covered by ' + sel(hit));
    }
  }

  out.missingAlt = 0; out.missingAltSample = [];
  for (var p = 0; p < imgs.length; p++) {
    if (!imgs[p].hasAttribute('alt') && visible(imgs[p])) {
      out.missingAlt++;
      if (out.missingAltSample.length < 5) out.missingAltSample.push(String(imgs[p].src || sel(imgs[p])).slice(0, 200));
    }
  }

  out.unlabeled = 0; out.unlabeledSample = [];
  var fields = doc.querySelectorAll('input:not([type=hidden]):not([type=submit]):not([type=button]),select,textarea');
  for (var q = 0; q < fields.length; q++) {
    if (visible(fields[q]) && !accessibleName(fields[q])) {
      out.unlabeled++;
      if (out.unlabeledSample.length < 5) out.unlabeledSample.push(sel(fields[q]));
    }
  }

  out.unnamed = 0; out.unnamedSample = [];
  var actionable = doc.querySelectorAll('button,a[href],[role=button]');
  for (var s2 = 0; s2 < actionable.length; s2++) {
    if (visible(actionable[s2]) && !accessibleName(actionable[s2])) {
      out.unnamed++;
      if (out.unnamedSample.length < 5) out.unnamedSample.push(sel(actionable[s2]));
    }
  }

  out.headings = [];
  var hs = doc.querySelectorAll('h1,h2,h3,h4,h5,h6');
  for (var t = 0; t < hs.length && t < 40; t++) out.headings.push(parseInt(hs[t].tagName.slice(1), 10));

  out.lowContrast = [];
  var sampled = doc.querySelectorAll('p,a,button,li,h1,h2,h3,label,td');
  for (var u = 0; u < sampled.length && u < 60 && out.lowContrast.length < 5; u++) {
    var node = sampled[u];
    if (!visible(node) || !(node.innerText || '').trim()) continue;
    var cs = getComputedStyle(node);
    var fg = luminance(cs.color), bg = solidBackground(node);
    if (fg === null || bg === null) continue;
    var ratio = (Math.max(fg, bg) + 0.05) / (Math.min(fg, bg) + 0.05);
    var size = parseFloat(cs.fontSize) || 16;
    var bold = parseInt(cs.fontWeight, 10) >= 700;
    var large = size >= 24 || (size >= 18.66 && bold);
    if (ratio < (large ? 3.0 : 4.5)) {
      out.lowContrast.push({ sel: sel(node), ratio: Math.round(ratio * 100) / 100, size: Math.round(size) });
    }
  }

  out.forms = [];
  var forms = doc.querySelectorAll('form');
  for (var v = 0; v < forms.length && out.forms.length < 10; v++) {
    var form = forms[v];
    var text = ((form.innerText || '') + ' ' + (form.action || '')).toLowerCase();
    out.forms.push({
      sel: sel(form),
      fields: form.querySelectorAll('input:not([type=hidden]),select,textarea').length,
      required: form.querySelectorAll('[required]').length,
      hasSubmit: !!form.querySelector('[type=submit],button:not([type=button])'),
      destructive: /delete|remove|purchase|buy |pay |payment|checkout|send |publish|unsubscribe|cancel account/.test(text)
    });
  }

  out.buttons = [];
  for (var w = 0; w < actionable.length && out.buttons.length < 24; w++) {
    var btn = actionable[w];
    if (!visible(btn) || btn.disabled) continue;
    var label = accessibleName(btn).slice(0, 80).toLowerCase();
    out.buttons.push({
      sel: sel(btn),
      text: label,
      href: (btn.tagName === 'A' ? String(btn.getAttribute('href') || '').slice(0, 200) : ''),
      destructive: /delete|remove|destroy|purchase|buy|pay\b|payment|send|publish|submit order|place order|unsubscribe|sign out|log ?out|deactivate/.test(label)
    });
  }

  out.perf = null;
  try {
    var nav = performance.getEntriesByType('navigation')[0];
    var paint = performance.getEntriesByType('paint');
    var resources = performance.getEntriesByType('resource');
    var transfer = 0, decoded = 0, largest = null;
    for (var x = 0; x < resources.length; x++) {
      transfer += resources[x].transferSize || 0;
      decoded += resources[x].decodedBodySize || 0;
      if (!largest || (resources[x].decodedBodySize || 0) > (largest.size || 0)) {
        largest = { url: String(resources[x].name).slice(0, 200), size: resources[x].decodedBodySize || 0 };
      }
    }
    var fcp = null;
    for (var y = 0; y < paint.length; y++) {
      if (paint[y].name === 'first-contentful-paint') fcp = Math.round(paint[y].startTime);
    }
    out.perf = {
      domContentLoaded: nav ? Math.round(nav.domContentLoadedEventEnd) : null,
      loadEventEnd: nav ? Math.round(nav.loadEventEnd) : null,
      fcp: fcp,
      transfer: transfer,
      decoded: decoded,
      resourceCount: resources.length,
      largest: largest
    };
  } catch (e) {}

  return JSON.stringify(out);
})()"##;

/// The reduced audit run at tablet/mobile sizes.
const RESPONSIVE_AUDIT: &str = r#"(function () {
  function sel(el) {
    if (!el || el.nodeType !== 1) return '';
    if (el.id) return '#' + el.id;
    var parts = [], node = el;
    while (node && node.nodeType === 1 && parts.length < 5) {
      var part = node.tagName.toLowerCase();
      if (node.classList && node.classList.length) part += '.' + node.classList[0];
      parts.unshift(part);
      if (node.id) { parts[0] = '#' + node.id; break; }
      node = node.parentElement;
    }
    return parts.join('>');
  }
  function visible(el) {
    var r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return false;
    var s = getComputedStyle(el);
    return s.display !== 'none' && s.visibility !== 'hidden';
  }
  var out = {};
  out.path = location.pathname;
  out.width = window.innerWidth;
  out.overflowX = document.documentElement.scrollWidth > window.innerWidth + 1;
  out.overflowWorst = '';
  if (out.overflowX && document.body) {
    var widest = null, right = window.innerWidth;
    var all = document.body.querySelectorAll('*');
    for (var i = 0; i < all.length && i < 1500; i++) {
      var r = all[i].getBoundingClientRect();
      if (r.right > right + 1 && r.width > 24) { widest = all[i]; right = r.right; }
    }
    if (widest) out.overflowWorst = sel(widest) + ' (' + Math.round(right - window.innerWidth) + 'px past viewport)';
  }
  out.tiny = [];
  var controls = document.querySelectorAll('button,a[href],input:not([type=hidden]),select');
  for (var j = 0; j < controls.length && out.tiny.length < 8; j++) {
    if (!visible(controls[j])) continue;
    var box = controls[j].getBoundingClientRect();
    if ((box.width < 24 || box.height < 24) && box.width > 0) {
      out.tiny.push(sel(controls[j]) + ' (' + Math.round(box.width) + 'x' + Math.round(box.height) + ')');
    }
  }
  out.offscreenModal = '';
  var dialogs = document.querySelectorAll('[role=dialog],[aria-modal=true],dialog[open]');
  for (var k = 0; k < dialogs.length; k++) {
    if (!visible(dialogs[k])) continue;
    var d = dialogs[k].getBoundingClientRect();
    if (d.right > window.innerWidth + 8 || d.left < -8 || d.width > window.innerWidth + 16) {
      out.offscreenModal = sel(dialogs[k]);
    }
  }
  return JSON.stringify(out);
})()"#;

/* --- webview plumbing --- */

fn webview(app: &AppHandle) -> Option<tauri::Webview> {
    app.get_webview(WEBVIEW_LABEL)
}

fn open_webview(app: &AppHandle, url: &str) -> Result<(), String> {
    let parsed: tauri::Url = url
        .parse()
        .map_err(|_| "That address could not be opened.".to_string())?;
    if let Some(view) = webview(app) {
        return view
            .navigate(parsed)
            .map_err(|error| format!("The page could not be opened: {error}"));
    }
    let window = app
        .get_window("main")
        .ok_or_else(|| "The main window is not available.".to_string())?;
    let builder = tauri::webview::WebviewBuilder::new(WEBVIEW_LABEL, WebviewUrl::External(parsed))
        .initialization_script(INSTRUMENT);
    // Off screen: a child webview floats above the app's HTML, so ProofCheck's
    // test page must never sit where the user is working.
    window
        .add_child(
            builder,
            LogicalPosition::new(-4_600.0, -4_600.0),
            LogicalSize::new(DESKTOP.0, DESKTOP.1),
        )
        .map_err(|error| format!("The test browser could not be opened: {error}"))?;
    Ok(())
}

fn close_webview(app: &AppHandle) {
    if let Some(view) = webview(app) {
        let _ = view.close();
    }
}

fn resize_webview(app: &AppHandle, width: f64, height: f64) {
    if let Some(view) = webview(app) {
        let _ = view.set_size(LogicalSize::new(width, height));
    }
}

/// Asks the page one question and reads one JSON string back — the
/// `take_selection` pattern. A page that does not answer in time answers
/// nothing; that is a data point, not an error.
fn eval_json(app: &AppHandle, script: &str) -> Option<String> {
    let view = webview(app)?;
    let (sender, receiver) = mpsc::channel::<String>();
    view.eval_with_callback(script, move |result| {
        let _ = sender.send(result);
    })
    .ok()?;
    receiver.recv_timeout(EVAL_TIMEOUT).ok()
}

/// `eval_with_callback` hands back a JSON value; page snippets return
/// `JSON.stringify(...)`, so the payload is a JSON string containing JSON.
/// Both layers parsed leniently, as `browser::parse_selection` does.
pub(crate) fn parse_payload(raw: &str) -> Option<Value> {
    let outer: Value = serde_json::from_str(raw.trim()).ok()?;
    match outer {
        Value::String(inner) => serde_json::from_str(&inner).ok(),
        other => Some(other),
    }
}

fn ask(app: &AppHandle, script: &str) -> Option<Value> {
    eval_json(app, script).and_then(|raw| parse_payload(&raw))
}

fn run_script(app: &AppHandle, script: &str) {
    if let Some(view) = webview(app) {
        let _ = view.eval(script);
    }
}

/// Navigates and waits for the document to finish loading, plus settle time
/// for client-side rendering. `false` means the page never reached
/// `readyState: complete` inside the timeout — recorded, never guessed over.
fn navigate_and_wait(app: &AppHandle, url: &str) -> bool {
    let parsed: tauri::Url = match url.parse() {
        Ok(parsed) => parsed,
        Err(_) => return false,
    };
    let Some(view) = webview(app) else {
        return false;
    };
    if view.navigate(parsed).is_err() {
        return false;
    }
    // The page being *left* also answers `readyState: complete` until the new
    // navigation commits, so the poll starts after a commit pause and trusts
    // an answer only once it names the target path — or, to allow redirects,
    // once the navigation has had two seconds to land wherever it goes.
    std::thread::sleep(Duration::from_millis(400));
    let deadline = now_millis() + NAV_TIMEOUT_MS;
    let redirect_grace = now_millis() + 2_000;
    let target_path = path_of(url);
    loop {
        std::thread::sleep(Duration::from_millis(250));
        if now_millis() > deadline {
            return false;
        }
        let Some(state) = ask(
            app,
            "JSON.stringify({state:document.readyState,url:location.href})",
        ) else {
            continue;
        };
        let ready = state.get("state").and_then(Value::as_str) == Some("complete");
        if !ready {
            continue;
        }
        let at = state.get("url").and_then(Value::as_str).unwrap_or_default();
        if path_of(at) == target_path || now_millis() > redirect_grace {
            break;
        }
    }
    std::thread::sleep(Duration::from_millis(SETTLE_MS));
    true
}

fn escape_js(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn bounded(text: &str) -> String {
    crate::credentials::redact(text)
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(MAX_EVIDENCE_CHARS)
        .collect()
}

/* --- the run context --- */

struct Ctx<'a> {
    app: &'a AppHandle,
    deadline: u64,
    /// Distinct console/error texts already turned into findings, so one
    /// error repeated on every page becomes breadth, not two hundred rows.
    seen_codes: BTreeSet<String>,
}

impl Ctx<'_> {
    fn expired(&self) -> bool {
        now_millis() > self.deadline
    }
}

fn evidence(kind: &str, page: &str, detail: &str) -> ProofCheckEvidence {
    ProofCheckEvidence {
        kind: kind.to_string(),
        at: now_millis(),
        page: page.to_string(),
        detail: bounded(detail),
    }
}

#[allow(clippy::too_many_arguments)]
fn push_finding(
    run: &mut ProofCheckRunRecord,
    code: String,
    title: &str,
    severity: Severity,
    category: Category,
    status: FindingStatus,
    page: &str,
    detected_by: TesterRole,
    expected: &str,
    actual: &str,
    impact: &str,
    reproduction: Vec<String>,
    suggested_fix: Option<String>,
    evidence_items: Vec<ProofCheckEvidence>,
) {
    // A tester the preset left out records nothing, wherever its check sits.
    // Gating here rather than around each block is what keeps a narrower
    // preset honest as checks are added: no finding, no check, no category.
    if !run.preset.runs_role(detected_by) || run.findings.len() >= MAX_FINDINGS {
        return;
    }
    let confidence = match status {
        FindingStatus::Confirmed => Confidence::High,
        FindingStatus::NeedsReview => Confidence::Low,
    };
    run.findings.push(ProofCheckFinding {
        id: String::new(),
        code,
        title: crate::credentials::redact(title),
        severity,
        category,
        status,
        confidence,
        page: page.to_string(),
        pages_affected: vec![page.to_string()],
        detected_by,
        expected: expected.to_string(),
        actual: crate::credentials::redact(actual),
        impact: impact.to_string(),
        reproduction,
        suggested_fix,
        evidence: evidence_items
            .into_iter()
            .take(MAX_EVIDENCE_PER_FINDING)
            .collect(),
        discovered_at: now_millis(),
    });
    if let Some(agent) = run.agent_mut(detected_by) {
        agent.findings += 1;
    }
}

fn set_agent(run: &mut ProofCheckRunRecord, role: TesterRole, state: AgentState, activity: &str) {
    if let Some(agent) = run.agent_mut(role) {
        agent.state = state;
        agent.activity = activity.to_string();
    }
}

fn agent_activity(run: &mut ProofCheckRunRecord, role: TesterRole, activity: &str) {
    if let Some(agent) = run.agent_mut(role) {
        if agent.state == AgentState::Waiting {
            agent.state = AgentState::Running;
        }
        agent.activity = activity.to_string();
    }
}

fn count_check(run: &mut ProofCheckRunRecord, role: TesterRole, checks: u32) {
    if !run.preset.runs_role(role) {
        return;
    }
    run.checks_completed += checks;
    if let Some(agent) = run.agent_mut(role) {
        agent.checks_completed += checks;
    }
}

/// A stable key for a console/error message: the first words, lowercased,
/// digits collapsed — so "Error: id 4132 not found" and "…id 9257…" merge.
pub(crate) fn message_code(prefix: &str, text: &str) -> String {
    let normalized: String = text
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .take(48)
        .collect();
    format!("{prefix}:{normalized}")
}

/* --- the drive --- */

/// Runs the whole check. Owns the run record for the duration; persists and
/// emits through the host on every meaningful transition; always leaves the
/// run in a terminal state. Never panics the app: every page answer is
/// optional, and an unanswerable page is recorded as such.
pub fn drive(
    app: &AppHandle,
    run: &mut ProofCheckRunRecord,
    credentials: Option<Credentials>,
    host: &EngineHost<'_>,
) {
    let started = now_millis();
    run.push_event(started, "started", "ProofCheck run started", None);
    run.push_event(
        started,
        "target",
        &format!("Target: {}", run.target_url),
        None,
    );
    (host.save)(run);

    let mut ctx = Ctx {
        app,
        deadline: started + run.max_duration_ms,
        seen_codes: BTreeSet::new(),
    };

    if let Err(error) = open_webview(app, &run.target_url) {
        run.status = ProofCheckRunStatus::Failed;
        run.failure_reason = Some(error);
        run.finished_at = Some(now_millis());
        run.push_event(
            now_millis(),
            "finished",
            "The test browser failed to open",
            None,
        );
        (host.save)(run);
        return;
    }

    let outcome = drive_inner(&mut ctx, run, credentials, host);
    close_webview(app);

    match outcome {
        Outcome::Finished => {
            run.status = ProofCheckRunStatus::Reviewing;
            set_agent(
                run,
                TesterRole::Reviewer,
                AgentState::Running,
                "Reviewing evidence",
            );
            (host.save)(run);
            super::review(run, now_millis());
            run.status = ProofCheckRunStatus::Complete;
            run.finished_at = Some(now_millis());
            run.push_event(now_millis(), "finished", "Run complete", None);
        }
        Outcome::Cancelled => {
            run.status = ProofCheckRunStatus::Cancelled;
            run.finished_at = Some(now_millis());
            // Findings collected before the stop are kept, and still need
            // their ids: an unnumbered finding cannot be expanded, selected,
            // or handed to ProofSwarm. No score or verdict is formed — the
            // tests that would justify one never finished.
            super::finalize_findings(run);
            for agent in &mut run.agents {
                if matches!(agent.state, AgentState::Running | AgentState::Waiting) {
                    agent.state = AgentState::Skipped;
                    agent.activity = "Cancelled".to_string();
                }
            }
            run.push_event(
                now_millis(),
                "finished",
                "Run cancelled — collected findings are preserved",
                None,
            );
        }
    }
    (host.save)(run);
}

enum Outcome {
    Finished,
    Cancelled,
}

fn drive_inner(
    ctx: &mut Ctx<'_>,
    run: &mut ProofCheckRunRecord,
    credentials: Option<Credentials>,
    host: &EngineHost<'_>,
) -> Outcome {
    run.status = ProofCheckRunStatus::Discovering;
    run.push_event(now_millis(), "discovery", "Loading the start page", None);
    (host.save)(run);

    // The queue seeds with the start URL and every priority path; discovered
    // links append behind them. BFS inside one origin, bounded by max_pages.
    let mut queue: Vec<String> = vec![run.target_url.clone()];
    for path in &run.priority_paths {
        queue.push(format!("{}{}", run.target_origin, path));
    }
    let mut discovered: BTreeSet<String> = queue.iter().filter_map(|url| normalized(url)).collect();
    let mut all_links: BTreeSet<String> = BTreeSet::new();
    // Pages that actually rendered something. The responsive pass samples
    // only these: re-measuring an empty document at three widths proves
    // nothing and would score the category for it.
    let mut rendered_paths: BTreeSet<String> = BTreeSet::new();
    let mut auth_attempted = false;
    let mut index = 0;

    while index < queue.len() {
        if (host.cancelled)() {
            return Outcome::Cancelled;
        }
        if ctx.expired() {
            let remaining = queue.len().saturating_sub(index) as u32;
            run.checks_skipped += remaining;
            run.push_event(
                now_millis(),
                "limit",
                &format!("Time limit reached — {remaining} queued pages not tested"),
                None,
            );
            break;
        }
        if run.pages_tested >= run.max_pages {
            run.push_event(now_millis(), "limit", "Page limit reached", None);
            break;
        }

        let url = queue[index].clone();
        index += 1;
        let path = path_of(&url);

        run.status = if run.pages_tested == 0 {
            ProofCheckRunStatus::Discovering
        } else {
            ProofCheckRunStatus::Testing
        };
        agent_activity(run, TesterRole::Functional, &format!("Loading {path}"));
        (host.save)(run);

        if !navigate_and_wait(ctx.app, &url) {
            let is_start = run.pages_tested == 0;
            push_finding(
                run,
                format!("page-unreachable:{path}"),
                &format!("Page {path} did not finish loading"),
                if is_start {
                    Severity::Critical
                } else {
                    Severity::Major
                },
                Category::Functionality,
                FindingStatus::Confirmed,
                &path,
                TesterRole::Functional,
                "The page loads within 20 seconds.",
                "The document never reached readyState \"complete\" inside the timeout.",
                if is_start {
                    "The product could not be tested from its entry point."
                } else {
                    "Users navigating here wait indefinitely or see nothing."
                },
                vec![format!("Open {url}"), "Wait 20 seconds".to_string()],
                None,
                vec![evidence(
                    "interaction",
                    &path,
                    "Navigation timeout after 20000ms",
                )],
            );
            if is_start {
                // Nothing was testable. The reviewer will call this
                // Inconclusive from pages_tested = 0; the roster records that
                // no tester got to run rather than leaving them "waiting".
                set_agent(
                    run,
                    TesterRole::Functional,
                    AgentState::Failed,
                    "Start page unreachable",
                );
                for role in TesterRole::ALL {
                    if !matches!(role, TesterRole::Functional | TesterRole::Reviewer) {
                        set_agent(run, role, AgentState::Skipped, "Start page unreachable");
                    }
                }
                return Outcome::Finished;
            }
            continue;
        }

        // A sign-in on the entry page is the product's front door. Until one
        // succeeds, everything behind it is untested — which is a statement
        // about coverage, not a readiness claim about a login screen.
        if run.pages_tested == 0 && password_on_screen(ctx) {
            run.auth_blocked = true;
            run.push_event(
                now_millis(),
                "auth",
                if credentials.is_some() {
                    "The entry page requires a sign-in"
                } else {
                    "The entry page requires a sign-in and no test credentials were supplied"
                },
                None,
            );
        }
        // One honest login attempt, only when credentials were supplied and a
        // password field is on screen. Success clears `auth_blocked`.
        if let Some(creds) = credentials.as_ref() {
            if !auth_attempted {
                auth_attempted = attempt_login(ctx, run, creds, &path, host);
            }
        }

        let rendered = audit_page(ctx, run, &path, &mut all_links, &mut queue, &mut discovered);
        if rendered {
            interact_with_page(ctx, run, &path, host);
            rendered_paths.insert(path.clone());
        }

        run.pages_tested += 1;
        if run.tested_paths.len() < MAX_TESTED_PATHS && !run.tested_paths.contains(&path) {
            run.tested_paths.push(path.clone());
        }
        run.pages_discovered = discovered.len().max(run.pages_tested as usize) as u32;
        (host.save)(run);
    }

    // Pages discovered but never visited still count against coverage.
    run.pages_discovered = discovered.len().max(run.pages_tested as usize) as u32;

    if (host.cancelled)() {
        return Outcome::Cancelled;
    }

    // Real HTTP statuses for discovered links, probed same-origin from the
    // page context. This is where dead ends get their evidence.
    if !ctx.expired() {
        check_links(ctx, run, &all_links);
    } else {
        run.checks_skipped += 1;
    }

    if (host.cancelled)() {
        return Outcome::Cancelled;
    }

    // Responsive pass: revisit a sample of tested pages at tablet and mobile
    // sizes. A sample is reported as a sample.
    if run.preset.runs_role(TesterRole::Responsive) {
        if ctx.expired() {
            set_agent(
                run,
                TesterRole::Responsive,
                AgentState::Skipped,
                "Cut off by the time limit",
            );
            run.checks_skipped += (run.tested_paths.len().min(RESPONSIVE_PAGE_SAMPLE) * 2) as u32;
        } else {
            responsive_pass(ctx, run, &rendered_paths, host);
        }
    }

    resize_webview(ctx.app, DESKTOP.0, DESKTOP.1);

    // Close out every tester that ran.
    //
    // A tester only completes if it actually observed something. One that
    // finished with no checks — because its preset left it out, or because
    // every page it reached had nothing to inspect — is Skipped, and the
    // reviewer excludes its category rather than scoring it 100 for silence.
    for role in [
        TesterRole::Functional,
        TesterRole::Visual,
        TesterRole::Accessibility,
        TesterRole::Reliability,
        TesterRole::Technical,
        TesterRole::Performance,
    ] {
        if run.agents.iter().any(|agent| {
            agent.role == role && matches!(agent.state, AgentState::Running | AgentState::Waiting)
        }) {
            let observed = run
                .agents
                .iter()
                .any(|agent| agent.role == role && agent.checks_completed > 0);
            let state = if run.preset.runs_role(role) && observed {
                AgentState::Complete
            } else {
                AgentState::Skipped
            };
            set_agent(
                run,
                role,
                state,
                if state == AgentState::Complete {
                    "Done"
                } else if run.preset.runs_role(role) {
                    "Nothing to check on the pages reached"
                } else {
                    "Not part of this preset"
                },
            );
        }
    }
    Outcome::Finished
}

/// Strips the fragment and trailing slash so `/a`, `/a/` and `/a#x` are one
/// page. Query strings are kept — they usually are different pages.
fn normalized(url: &str) -> Option<String> {
    let mut parsed = tauri::Url::parse(url).ok()?;
    parsed.set_fragment(None);
    let text = parsed.to_string();
    Some(text.trim_end_matches('/').to_string())
}

fn path_of(url: &str) -> String {
    tauri::Url::parse(url)
        .map(|parsed| {
            let path = parsed.path().to_string();
            if path.is_empty() {
                "/".to_string()
            } else {
                path
            }
        })
        .unwrap_or_else(|_| "/".to_string())
}

/* --- the page audit: visual, accessibility, technical, performance --- */

/// Audits one page. Returns whether it rendered anything: a page with no
/// content supports no conclusion about layout, controls, or paint, and the
/// callers use that to avoid crediting checks against an empty document.
fn audit_page(
    ctx: &mut Ctx<'_>,
    run: &mut ProofCheckRunRecord,
    path: &str,
    all_links: &mut BTreeSet<String>,
    queue: &mut Vec<String>,
    discovered: &mut BTreeSet<String>,
) -> bool {
    agent_activity(
        run,
        TesterRole::Visual,
        &format!("Inspecting layout on {path}"),
    );
    agent_activity(run, TesterRole::Accessibility, &format!("Checking {path}"));
    agent_activity(run, TesterRole::Performance, &format!("Measuring {path}"));

    let Some(audit) = ask(ctx.app, AUDIT) else {
        run.checks_skipped += 1;
        run.push_event(
            now_millis(),
            "limit",
            &format!("{path} did not answer the page audit"),
            None,
        );
        return false;
    };

    // Discovery: same-origin links join the queue.
    if let Some(links) = audit.get("links").and_then(Value::as_array) {
        for link in links {
            let Some(href) = link.get("href").and_then(Value::as_str) else {
                continue;
            };
            let Some(normal) = normalized(href) else {
                continue;
            };
            all_links.insert(format!(
                "{}|{}",
                normal,
                if link.get("nav").and_then(Value::as_bool).unwrap_or(false) {
                    "nav"
                } else {
                    ""
                }
            ));
            if super::in_scope(&normal, &run.target_origin, &run.ignore_paths)
                && discovered.insert(normal.clone())
            {
                queue.push(normal);
            }
        }
    }

    let str_of = |key: &str| {
        audit
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let num_of = |key: &str| audit.get(key).and_then(Value::as_u64).unwrap_or(0);
    let bool_of = |key: &str| audit.get(key).and_then(Value::as_bool).unwrap_or(false);
    let list_of = |key: &str| -> Vec<String> {
        audit
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };

    // A page that renders nothing is a functional failure, not a style note.
    if num_of("bodyChildren") == 0 || num_of("textLength") == 0 {
        let is_start = run.pages_tested == 0;
        push_finding(
            run,
            format!("page-blank:{path}"),
            &format!("Page {path} renders no visible content"),
            if is_start {
                Severity::Critical
            } else {
                Severity::Major
            },
            Category::Functionality,
            FindingStatus::Confirmed,
            path,
            TesterRole::Functional,
            "The page renders visible content.",
            "The document loaded but the body holds no visible text or elements.",
            "Users see a blank page.",
            vec![format!("Open {}{}", run.target_origin, path)],
            None,
            vec![evidence(
                "dom",
                path,
                &format!(
                    "bodyChildren={} textLength={}",
                    num_of("bodyChildren"),
                    num_of("textLength")
                ),
            )],
        );
        count_check(run, TesterRole::Functional, 1);
        // Nothing rendered, so there is no layout to inspect, no control to
        // name and no paint to measure. Crediting those testers with a clean
        // pass here is how an empty page scores well; they record nothing
        // instead, and the reviewer excludes their categories.
        //
        // The runtime signals still matter — a console error or a failed
        // request is usually the reason the page is blank.
        drain_instrumentation(ctx, run, path);
        return false;
    }
    count_check(run, TesterRole::Functional, 1);

    /* visual */
    if bool_of("overflowX") {
        push_finding(
            run,
            "horizontal-overflow-desktop".to_string(),
            "Horizontal overflow at desktop width",
            Severity::Minor,
            Category::UiUx,
            FindingStatus::Confirmed,
            path,
            TesterRole::Visual,
            "Content fits the viewport width.",
            "The document scrolls horizontally at 1280px.",
            "Users see a sideways scrollbar and clipped layout.",
            vec![format!("Open {path} at a 1280px-wide window")],
            Some("Constrain the offending element to the viewport width.".to_string()),
            vec![evidence("measurement", path, &str_of("overflowWorst"))],
        );
    }
    let clipped = list_of("clipped");
    if !clipped.is_empty() {
        push_finding(
            run,
            "text-clipping".to_string(),
            "Text is clipped mid-content",
            Severity::Minor,
            Category::UiUx,
            FindingStatus::Confirmed,
            path,
            TesterRole::Visual,
            "Text is fully readable or intentionally truncated with an ellipsis.",
            &format!(
                "{} element(s) cut text off without an ellipsis.",
                clipped.len()
            ),
            "Labels and content become unreadable.",
            vec![format!("Open {path} and inspect the listed elements")],
            None,
            vec![evidence("dom", path, &clipped.join("\n"))],
        );
    }
    let broken_images = list_of("brokenImages");
    if !broken_images.is_empty() {
        push_finding(
            run,
            "broken-image".to_string(),
            "Images fail to load",
            Severity::Minor,
            Category::UiUx,
            FindingStatus::Confirmed,
            path,
            TesterRole::Visual,
            "Every rendered image loads.",
            &format!(
                "{} image(s) completed loading with zero natural width.",
                broken_images.len()
            ),
            "Broken image placeholders appear in the layout.",
            vec![format!("Open {path}")],
            Some("Fix or remove the listed image sources.".to_string()),
            vec![evidence("dom", path, &broken_images.join("\n"))],
        );
    }
    let overlaps = list_of("overlaps");
    if !overlaps.is_empty() {
        push_finding(
            run,
            "element-overlap".to_string(),
            "Interactive elements appear covered by other elements",
            Severity::Minor,
            Category::UiUx,
            FindingStatus::NeedsReview,
            path,
            TesterRole::Visual,
            "Controls are hit-testable at their centre point.",
            &format!(
                "{} control(s) were not the top element at their own centre.",
                overlaps.len()
            ),
            "If real, these controls cannot be clicked.",
            vec![format!("Open {path} and try clicking the listed controls")],
            None,
            vec![evidence("dom", path, &overlaps.join("\n"))],
        );
    }
    count_check(run, TesterRole::Visual, 4);

    /* accessibility */
    let missing_alt = num_of("missingAlt");
    if missing_alt > 0 {
        push_finding(
            run,
            "missing-alt".to_string(),
            "Images without alt text",
            Severity::Minor,
            Category::Accessibility,
            FindingStatus::Confirmed,
            path,
            TesterRole::Accessibility,
            "Meaningful images carry alt text; decorative ones carry alt=\"\".",
            &format!("{missing_alt} visible image(s) have no alt attribute."),
            "Screen-reader users get no description of these images.",
            vec![format!("Audit {path} with any accessibility inspector")],
            Some("Add alt text to the listed images.".to_string()),
            vec![evidence(
                "dom",
                path,
                &list_of("missingAltSample").join("\n"),
            )],
        );
    }
    let unlabeled = num_of("unlabeled");
    if unlabeled > 0 {
        push_finding(
            run,
            "missing-label".to_string(),
            "Form fields without an accessible name",
            Severity::Major,
            Category::Accessibility,
            FindingStatus::Confirmed,
            path,
            TesterRole::Accessibility,
            "Every form field has a label, aria-label, or associated text.",
            &format!("{unlabeled} visible field(s) expose no accessible name."),
            "Assistive-technology users cannot tell what these fields are for.",
            vec![format!("Open {path} and inspect the listed fields")],
            Some("Associate a label with each listed field.".to_string()),
            vec![evidence(
                "dom",
                path,
                &list_of("unlabeledSample").join("\n"),
            )],
        );
    }
    let unnamed = num_of("unnamed");
    if unnamed > 0 {
        push_finding(
            run,
            "unnamed-control".to_string(),
            "Buttons or links without an accessible name",
            Severity::Major,
            Category::Accessibility,
            FindingStatus::Confirmed,
            path,
            TesterRole::Accessibility,
            "Every actionable control has a readable name.",
            &format!("{unnamed} control(s) expose no accessible name."),
            "Assistive-technology users cannot tell what these controls do.",
            vec![format!("Open {path} and inspect the listed controls")],
            Some("Give each listed control text or an aria-label.".to_string()),
            vec![evidence("dom", path, &list_of("unnamedSample").join("\n"))],
        );
    }
    if let Some(headings) = audit.get("headings").and_then(Value::as_array) {
        let levels: Vec<u64> = headings.iter().filter_map(Value::as_u64).collect();
        let jumped = levels.windows(2).any(|pair| pair[1] > pair[0] + 1);
        if jumped {
            push_finding(
                run,
                "heading-order".to_string(),
                "Heading levels jump",
                Severity::Minor,
                Category::Accessibility,
                FindingStatus::Confirmed,
                path,
                TesterRole::Accessibility,
                "Heading levels descend one step at a time.",
                &format!("Heading sequence on this page: {levels:?}"),
                "Screen-reader document outlines become misleading.",
                vec![format!("Inspect the heading structure of {path}")],
                None,
                vec![evidence("dom", path, &format!("{levels:?}"))],
            );
        }
    }
    if !bool_of("lang") {
        push_finding(
            run,
            "missing-lang".to_string(),
            "The document declares no language",
            Severity::Minor,
            Category::Accessibility,
            FindingStatus::Confirmed,
            path,
            TesterRole::Accessibility,
            "<html> carries a lang attribute.",
            "The html element has no lang attribute.",
            "Screen readers may pronounce the page in the wrong language.",
            vec![format!("View the source of {path}")],
            Some("Add lang=\"…\" to the html element.".to_string()),
            vec![evidence("dom", path, "html[lang] absent")],
        );
    }
    if let Some(contrast) = audit.get("lowContrast").and_then(Value::as_array) {
        if !contrast.is_empty() {
            let detail: Vec<String> = contrast
                .iter()
                .filter_map(|entry| {
                    Some(format!(
                        "{} ratio {} at {}px",
                        entry.get("sel")?.as_str()?,
                        entry.get("ratio")?.as_f64()?,
                        entry.get("size")?.as_u64()?,
                    ))
                })
                .collect();
            push_finding(
                run,
                "low-contrast".to_string(),
                "Text below the measurable contrast threshold",
                Severity::Minor,
                Category::Accessibility,
                FindingStatus::Confirmed,
                path,
                TesterRole::Accessibility,
                "Body text reaches 4.5:1 against its background (3:1 for large text).",
                &format!(
                    "{} sampled element(s) measured below threshold.",
                    detail.len()
                ),
                "Low-vision users struggle to read this text.",
                vec![format!("Inspect the listed elements on {path}")],
                None,
                vec![evidence("measurement", path, &detail.join("\n"))],
            );
        }
    }
    count_check(run, TesterRole::Accessibility, 6);

    /* technical: drain what the instrumentation captured on this page */
    drain_instrumentation(ctx, run, path);

    /* performance: only numbers the browser actually recorded */
    if let Some(perf) = audit.get("perf").filter(|value| !value.is_null()) {
        let load = perf
            .get("loadEventEnd")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let fcp = perf.get("fcp").and_then(Value::as_u64);
        let decoded = perf.get("decoded").and_then(Value::as_u64).unwrap_or(0);
        let resources = perf
            .get("resourceCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let largest = perf
            .get("largest")
            .and_then(|entry| {
                Some(format!(
                    "largest resource: {} ({} KB)",
                    entry.get("url")?.as_str()?,
                    entry.get("size")?.as_u64()? / 1024,
                ))
            })
            .unwrap_or_default();
        let measurement = format!(
            "loadEventEnd={load}ms fcp={}ms decoded={}KB resources={resources} {largest}",
            fcp.map(|value| value.to_string())
                .unwrap_or_else(|| "n/a".to_string()),
            decoded / 1024,
        );
        if load > 2_500 {
            push_finding(
                run,
                "slow-load".to_string(),
                "Slow initial load",
                if load > 5_000 {
                    Severity::Major
                } else {
                    Severity::Minor
                },
                Category::Performance,
                FindingStatus::Confirmed,
                path,
                TesterRole::Performance,
                "The load event completes within 2.5 seconds.",
                &format!("loadEventEnd measured at {load}ms."),
                "Users wait noticeably before the page is usable.",
                vec![format!("Load {path} and watch the network panel")],
                None,
                vec![evidence("measurement", path, &measurement)],
            );
        }
        if let Some(fcp) = fcp {
            if fcp > 3_000 {
                push_finding(
                    run,
                    "slow-fcp".to_string(),
                    "Slow first contentful paint",
                    if fcp > 6_000 {
                        Severity::Major
                    } else {
                        Severity::Minor
                    },
                    Category::Performance,
                    FindingStatus::Confirmed,
                    path,
                    TesterRole::Performance,
                    "First content paints within 3 seconds.",
                    &format!("first-contentful-paint measured at {fcp}ms."),
                    "The page appears frozen while it starts.",
                    vec![format!("Load {path}")],
                    None,
                    vec![evidence("measurement", path, &measurement)],
                );
            }
        }
        if decoded > 10 * 1024 * 1024 {
            push_finding(
                run,
                "heavy-page".to_string(),
                "Very heavy page weight",
                Severity::Minor,
                Category::Performance,
                FindingStatus::Confirmed,
                path,
                TesterRole::Performance,
                "A page loads a reasonable resource weight.",
                &format!(
                    "{} MB of decoded resources on one page.",
                    decoded / (1024 * 1024)
                ),
                "Slow connections pay for this on every visit.",
                vec![format!("Load {path} with the network panel open")],
                None,
                vec![evidence("measurement", path, &measurement)],
            );
        }
        if resources > 150 {
            push_finding(
                run,
                "many-requests".to_string(),
                "Excessive request count",
                Severity::Minor,
                Category::Performance,
                FindingStatus::Confirmed,
                path,
                TesterRole::Performance,
                "A page keeps its request count reasonable.",
                &format!("{resources} resources requested by one page."),
                "Each request adds latency, especially on mobile networks.",
                vec![format!("Load {path} with the network panel open")],
                None,
                vec![evidence("measurement", path, &measurement)],
            );
        }
        count_check(run, TesterRole::Performance, 4);
    }
    true
}

/// Turns the instrumentation buffers into technical findings. Every entry is
/// a captured event; dedup across pages happens in the reviewer via the
/// message-derived code.
fn drain_instrumentation(ctx: &mut Ctx<'_>, run: &mut ProofCheckRunRecord, path: &str) {
    agent_activity(
        run,
        TesterRole::Technical,
        &format!("Reviewing console and network on {path}"),
    );
    let Some(drained) = ask(
        ctx.app,
        "JSON.stringify(window.__pc ? {console: window.__pc.console.splice(0), errors: window.__pc.errors.splice(0), net: window.__pc.net.splice(0)} : null)",
    ) else {
        return;
    };
    let list = |key: &str| -> Vec<Value> {
        drained
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };

    for error in list("errors") {
        let text = error
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if text.is_empty() {
            continue;
        }
        let code = message_code("uncaught-exception", &text);
        if !ctx.seen_codes.insert(format!("{code}|{path}")) {
            continue;
        }
        push_finding(
            run,
            code,
            &format!("Uncaught exception: {}", title_of(&text)),
            Severity::Major,
            Category::Reliability,
            FindingStatus::Confirmed,
            path,
            TesterRole::Technical,
            "No uncaught exceptions while the page runs.",
            &text,
            "Script state after an uncaught exception is unpredictable.",
            vec![format!("Open {path} with the console open")],
            None,
            vec![evidence("console", path, &text)],
        );
    }

    for entry in list("console") {
        let level = entry.get("level").and_then(Value::as_str).unwrap_or("");
        if level != "error" {
            continue;
        }
        let text = entry
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if text.is_empty() {
            continue;
        }
        let code = message_code("console-error", &text);
        if !ctx.seen_codes.insert(format!("{code}|{path}")) {
            continue;
        }
        push_finding(
            run,
            code,
            &format!("Console error: {}", title_of(&text)),
            Severity::Minor,
            Category::Reliability,
            FindingStatus::Confirmed,
            path,
            TesterRole::Technical,
            "The console stays free of errors.",
            &text,
            "Errors in production consoles usually mark real defects.",
            vec![format!("Open {path} with the console open")],
            None,
            vec![evidence("console", path, &text)],
        );
    }

    for entry in list("net") {
        let url = entry
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let status = entry.get("status").and_then(Value::as_i64).unwrap_or(0);
        let kind = entry.get("kind").and_then(Value::as_str).unwrap_or("");
        if url.is_empty() {
            continue;
        }
        let (code_prefix, title, severity, category, impact) = if kind == "resource" {
            (
                "broken-asset",
                "A page resource failed to load",
                Severity::Minor,
                Category::UiUx,
                "Missing scripts, styles or media degrade the page.",
            )
        } else {
            (
                "network-failure",
                "An API request failed",
                Severity::Major,
                Category::Reliability,
                "Features backed by this request do not work.",
            )
        };
        let code = message_code(code_prefix, &url);
        if !ctx.seen_codes.insert(format!("{code}|{path}")) {
            continue;
        }
        let detail = format!("{kind} {url} → status {status}");
        push_finding(
            run,
            code,
            title,
            severity,
            category,
            FindingStatus::Confirmed,
            path,
            TesterRole::Technical,
            "Requests the page makes succeed.",
            &detail,
            impact,
            vec![format!("Open {path} with the network panel open")],
            None,
            vec![evidence("network", path, &detail)],
        );
    }
    count_check(run, TesterRole::Technical, 3);
}

fn title_of(text: &str) -> String {
    text.chars().take(80).collect()
}

/* --- interactions: functional and reliability --- */

fn interact_with_page(
    ctx: &mut Ctx<'_>,
    run: &mut ProofCheckRunRecord,
    path: &str,
    host: &EngineHost<'_>,
) {
    if ctx.expired() || (host.cancelled)() {
        return;
    }
    let Some(audit) = ask(
        ctx.app,
        // `guarded` marks a submit whose form is already invalid: the browser
        // will refuse that click, which is validation working rather than a
        // control that does nothing.
        "JSON.stringify({buttons: (function(){var out=[];var els=document.querySelectorAll('button,[role=button]');for(var i=0;i<els.length&&out.length<24;i++){var el=els[i];var r=el.getBoundingClientRect();if(r.width<1||r.height<1||el.disabled)continue;var t=((el.getAttribute('aria-label')||el.innerText||'').trim().slice(0,80)).toLowerCase();var form=el.form||(el.closest?el.closest('form'):null);var submits=(el.tagName==='BUTTON'&&el.type!=='button')||el.type==='submit';var guarded=!!(form&&submits&&typeof form.checkValidity==='function'&&!form.checkValidity());out.push({idx:i,text:t,guarded:guarded});}return out;})()})",
    ) else {
        return;
    };
    let destructive = |text: &str| {
        const PATTERNS: [&str; 14] = [
            "delete",
            "remove",
            "destroy",
            "purchase",
            "buy",
            "pay",
            "payment",
            "send",
            "publish",
            "place order",
            "unsubscribe",
            "sign out",
            "log out",
            "deactivate",
        ];
        PATTERNS.iter().any(|pattern| text.contains(pattern))
    };

    let buttons: Vec<(u64, String, bool)> = audit
        .get("buttons")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let idx = item.get("idx")?.as_u64()?;
                    let text = item.get("text")?.as_str()?.to_string();
                    let guarded = item
                        .get("guarded")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    Some((idx, text, guarded))
                })
                .collect()
        })
        .unwrap_or_default();

    let mut skipped_destructive = 0;
    let mut clicked = 0usize;
    let mut unresponsive: Vec<String> = Vec::new();

    for (idx, text, guarded) in &buttons {
        if clicked >= MAX_CLICKS_PER_PAGE || ctx.expired() || (host.cancelled)() {
            break;
        }
        if !run.allow_destructive && destructive(text) {
            skipped_destructive += 1;
            continue;
        }
        agent_activity(
            run,
            TesterRole::Functional,
            &format!(
                "Clicking \"{}\" on {path}",
                if text.is_empty() { "(unnamed)" } else { text }
            ),
        );

        run_script(
            ctx.app,
            &format!(
                "(function(){{var els=document.querySelectorAll('button,[role=button]');var el=els[{idx}];if(el){{window.__pc.mutations=0;window.__pcUrlBefore=location.href;el.click();}}}})();"
            ),
        );
        std::thread::sleep(Duration::from_millis(INTERACTION_WAIT_MS));
        clicked += 1;
        count_check(run, TesterRole::Functional, 1);

        let Some(after) = ask(
            ctx.app,
            "JSON.stringify({url:location.href,before:window.__pcUrlBefore||'',mut:window.__pc?window.__pc.mutations:0,dialog:(function(){var d=document.querySelector('[role=dialog],[aria-modal=true],dialog[open]');if(!d)return '';var r=d.getBoundingClientRect();return r.width>0?'open':'';})()})",
        ) else {
            continue;
        };
        let url_after = after.get("url").and_then(Value::as_str).unwrap_or("");
        let url_before = after.get("before").and_then(Value::as_str).unwrap_or("");
        let mutations = after.get("mut").and_then(Value::as_u64).unwrap_or(0);
        let dialog_open = after.get("dialog").and_then(Value::as_str) == Some("open");

        if dialog_open {
            test_modal_close(ctx, run, path, text);
        } else if !url_before.is_empty() && url_after != url_before {
            // Real navigation happened. Walk back so the loop continues on
            // the page it was testing; that round trip is itself a check.
            run_script(ctx.app, "history.back()");
            std::thread::sleep(Duration::from_millis(INTERACTION_WAIT_MS));
            let returned = ask(ctx.app, "JSON.stringify({url:location.href})")
                .and_then(|value| value.get("url").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_default();
            run.flows_tested += 1;
            count_check(run, TesterRole::Reliability, 1);
            if returned.trim_end_matches('/') != url_before.trim_end_matches('/') {
                push_finding(
                    run,
                    "back-navigation".to_string(),
                    "Back navigation does not restore the previous page",
                    Severity::Major,
                    Category::Reliability,
                    FindingStatus::NeedsReview,
                    path,
                    TesterRole::Reliability,
                    "The browser back button returns to the previous page.",
                    &format!("After navigating and going back, the URL was {returned} instead of {url_before}."),
                    "Users lose their place when they use the back button.",
                    vec![
                        format!("Open {path}"),
                        format!("Click \"{text}\""),
                        "Press the browser back button".to_string(),
                    ],
                    None,
                    vec![evidence("interaction", path, &format!("back() landed on {returned}"))],
                );
                // Re-anchor the engine on the page under test.
                navigate_and_wait(ctx.app, &format!("{}{}", run.target_origin, path));
            }
        } else if *guarded {
            // The browser blocked this submit because the form is invalid.
            // That is the validation doing its job, not a dead control, and
            // reporting it as one is how a well-built form gets a bug filed
            // against it.
            count_check(run, TesterRole::Functional, 1);
        } else if mutations == 0 && unresponsive.len() < 3 && !text.is_empty() {
            unresponsive.push(text.clone());
        }
    }

    if !unresponsive.is_empty() {
        push_finding(
            run,
            "unresponsive-control".to_string(),
            "Buttons produced no observable response",
            Severity::Minor,
            Category::Functionality,
            FindingStatus::NeedsReview,
            path,
            TesterRole::Functional,
            "Clicking a button produces some visible or navigational effect.",
            &format!(
                "Clicking {} produced no navigation, DOM change, or dialog within {}ms.",
                unresponsive
                    .iter()
                    .map(|name| format!("\"{name}\""))
                    .collect::<Vec<_>>()
                    .join(", "),
                INTERACTION_WAIT_MS
            ),
            "If real, these controls silently do nothing.",
            vec![format!("Open {path} and click the listed buttons")],
            None,
            vec![evidence("interaction", path, &unresponsive.join("\n"))],
        );
    }
    if skipped_destructive > 0 {
        run.push_event(
            now_millis(),
            "limit",
            &format!(
                "{skipped_destructive} control(s) on {path} skipped by destructive-action protection"
            ),
            None,
        );
    }

    if run.preset.runs_role(TesterRole::Reliability) {
        reliability_probes(ctx, run, path, host);
    }
    form_checks(ctx, run, path);
}

fn test_modal_close(ctx: &mut Ctx<'_>, run: &mut ProofCheckRunRecord, path: &str, opener: &str) {
    run_script(
        ctx.app,
        "(function(){document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));var c=document.querySelector('[role=dialog] [aria-label*=close i],[role=dialog] button.close,[aria-modal=true] [aria-label*=close i],dialog[open] [aria-label*=close i]');if(c)c.click();})();",
    );
    std::thread::sleep(Duration::from_millis(INTERACTION_WAIT_MS));
    let still_open = ask(
        ctx.app,
        "JSON.stringify({open:(function(){var d=document.querySelector('[role=dialog],[aria-modal=true],dialog[open]');if(!d)return false;var r=d.getBoundingClientRect();return r.width>0;})()})",
    )
    .and_then(|value| value.get("open").and_then(Value::as_bool))
    .unwrap_or(false);
    run.flows_tested += 1;
    count_check(run, TesterRole::Functional, 1);
    if still_open {
        push_finding(
            run,
            "modal-no-close".to_string(),
            "A dialog cannot be dismissed",
            Severity::Major,
            Category::Functionality,
            FindingStatus::Confirmed,
            path,
            TesterRole::Functional,
            "An open dialog closes on Escape or its close control.",
            "The dialog stayed open after Escape and a click on its close control.",
            "Users get stuck behind the dialog.",
            vec![
                format!("Open {path}"),
                format!("Click \"{opener}\""),
                "Press Escape, then the dialog's close button".to_string(),
            ],
            None,
            vec![evidence(
                "interaction",
                path,
                "dialog still open after Escape + close click",
            )],
        );
        // Leave the page rather than the modal: reload restores a clean slate.
        navigate_and_wait(ctx.app, &format!("{}{}", run.target_origin, path));
    }
}

/// Rapid clicks and oversized input — the safe subset of edge cases, drained
/// for errors afterwards so evidence is captured, not assumed.
fn reliability_probes(
    ctx: &mut Ctx<'_>,
    run: &mut ProofCheckRunRecord,
    path: &str,
    host: &EngineHost<'_>,
) {
    if ctx.expired() || (host.cancelled)() || run.pages_tested >= 3 {
        return;
    }
    agent_activity(
        run,
        TesterRole::Reliability,
        &format!("Edge cases on {path}"),
    );

    // Rapid repeated clicks on the first safe button.
    run_script(
        ctx.app,
        "(function(){var els=document.querySelectorAll('button,[role=button]');for(var i=0;i<els.length;i++){var el=els[i];var t=((el.getAttribute('aria-label')||el.innerText||'')+'').toLowerCase();if(el.disabled)continue;if(/delete|remove|purchase|buy|pay|send|publish|order|unsubscribe|sign out|log ?out/.test(t))continue;el.click();el.click();el.click();return;}})();",
    );
    std::thread::sleep(Duration::from_millis(600));
    count_check(run, TesterRole::Reliability, 1);

    // Oversized input into the first text field, no submission.
    run_script(
        ctx.app,
        "(function(){var el=document.querySelector('input[type=text],input[type=search],input:not([type]),textarea');if(!el)return;var v='';for(var i=0;i<200;i++)v+='0123456789';el.value=v;el.dispatchEvent(new Event('input',{bubbles:true}));})();",
    );
    std::thread::sleep(Duration::from_millis(400));
    count_check(run, TesterRole::Reliability, 1);

    // Anything either probe threw lands in the buffers; attribute it here.
    let before = run.findings.len();
    drain_instrumentation(ctx, run, path);
    let after = run.findings.len();
    if after > before {
        run.push_event(
            now_millis(),
            "finding",
            &format!(
                "Edge-case probes on {path} surfaced {} error(s)",
                after - before
            ),
            None,
        );
    }
}

/// Form checks that stay safe: client-side validation is read through the
/// constraint API without submitting anything on a non-local target.
fn form_checks(ctx: &mut Ctx<'_>, run: &mut ProofCheckRunRecord, path: &str) {
    let Some(forms) = ask(
        ctx.app,
        "JSON.stringify((function(){var out=[];var forms=document.querySelectorAll('form');for(var i=0;i<forms.length&&out.length<6;i++){var f=forms[i];out.push({idx:i,fields:f.querySelectorAll('input:not([type=hidden]),select,textarea').length,required:f.querySelectorAll('[required]').length,valid:f.checkValidity()});}return out;})())",
    ) else {
        return;
    };
    let Some(list) = forms.as_array() else {
        return;
    };
    if list.is_empty() {
        return;
    }
    agent_activity(
        run,
        TesterRole::Functional,
        &format!("Checking forms on {path}"),
    );
    for form in list {
        let fields = form.get("fields").and_then(Value::as_u64).unwrap_or(0);
        let required = form.get("required").and_then(Value::as_u64).unwrap_or(0);
        let valid_empty = form.get("valid").and_then(Value::as_bool).unwrap_or(true);
        count_check(run, TesterRole::Functional, 1);
        if fields >= 2 && required == 0 && valid_empty {
            push_finding(
                run,
                "form-no-validation".to_string(),
                "A form declares no client-side validation",
                Severity::Suggestion,
                Category::Functionality,
                FindingStatus::Confirmed,
                path,
                TesterRole::Functional,
                "Forms mark required fields so empty submissions are caught in the browser.",
                &format!("A {fields}-field form validates as complete while empty."),
                "Empty submissions reach the server unless it validates on its own.",
                vec![format!("Open {path} and submit the form empty")],
                Some("Mark the mandatory fields required.".to_string()),
                vec![evidence(
                    "dom",
                    path,
                    &format!("form fields={fields} required=0 checkValidity()=true"),
                )],
            );
        }
    }
    run.flows_tested += 1;
}

/// Whether a password field is on screen right now.
///
/// Visibility, not presence: an application that signs you in by hiding its
/// login form leaves the fields in the DOM, so `querySelector` alone reports
/// every such sign-in as a failure.
const VISIBLE_PASSWORD: &str = "(function(){\
  var els=document.querySelectorAll('input[type=password]');\
  for(var i=0;i<els.length;i++){\
    var r=els[i].getBoundingClientRect();var s=getComputedStyle(els[i]);\
    if(r.width>0&&r.height>0&&s.display!=='none'&&s.visibility!=='hidden')\
      return JSON.stringify({visible:true});\
  }\
  return JSON.stringify({visible:false});\
})()";

fn password_on_screen(ctx: &Ctx<'_>) -> bool {
    ask(ctx.app, VISIBLE_PASSWORD)
        .and_then(|value| value.get("visible").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// One login attempt, only with supplied credentials. Success and failure
/// are both recorded from what the page did — never assumed.
fn attempt_login(
    ctx: &mut Ctx<'_>,
    run: &mut ProofCheckRunRecord,
    creds: &Credentials,
    path: &str,
    host: &EngineHost<'_>,
) -> bool {
    if !password_on_screen(ctx) {
        return false;
    }
    run.push_event(
        now_millis(),
        "auth",
        &format!("Login form found on {path} — attempting sign-in"),
        None,
    );
    agent_activity(run, TesterRole::Functional, "Attempting sign-in");
    (host.save)(run);

    run_script(
        ctx.app,
        &format!(
            "(function(){{var pw=document.querySelector('input[type=password]');if(!pw)return;var form=pw.closest('form')||document;var user=form.querySelector('input[type=email],input[type=text],input:not([type])');if(user){{user.value={user};user.dispatchEvent(new Event('input',{{bubbles:true}}));}}pw.value={pass};pw.dispatchEvent(new Event('input',{{bubbles:true}}));var submit=form.querySelector('[type=submit],button:not([type=button])');if(submit)submit.click();else if(pw.form)pw.form.submit();}})();",
            user = escape_js(&creds.username),
            pass = escape_js(&creds.password),
        ),
    );
    std::thread::sleep(Duration::from_millis(2_500));
    run.flows_tested += 1;
    count_check(run, TesterRole::Functional, 1);

    // Signed in when the login form is no longer on screen — whether the app
    // navigated away, replaced it, or simply hid it in place.
    let signed_in = !password_on_screen(ctx);
    if signed_in {
        run.auth_blocked = false;
        run.push_event(
            now_millis(),
            "auth",
            "Sign-in succeeded — authenticated pages are in scope",
            None,
        );
    } else {
        run.push_event(
            now_millis(),
            "auth",
            "Sign-in attempt did not clear the login form",
            None,
        );
        push_finding(
            run,
            "login-attempt-failed".to_string(),
            "Sign-in with the supplied test credentials did not complete",
            Severity::Major,
            Category::Functionality,
            FindingStatus::NeedsReview,
            path,
            TesterRole::Functional,
            "Submitting valid credentials signs the user in.",
            "After submitting the supplied credentials, the login form was still present.",
            "If the credentials were valid, users cannot sign in.",
            vec![
                format!("Open {path}"),
                "Fill the login form with the test credentials".to_string(),
                "Submit".to_string(),
            ],
            None,
            vec![evidence(
                "interaction",
                path,
                "password field still present 2.5s after submit",
            )],
        );
    }
    true
}

/* --- link probing and responsive pass --- */

/// Same-origin GET probes from the page context: real statuses for every
/// discovered link, bounded, without ever leaving the origin.
fn check_links(ctx: &mut Ctx<'_>, run: &mut ProofCheckRunRecord, all_links: &BTreeSet<String>) {
    let candidates: Vec<(String, bool)> = all_links
        .iter()
        .filter_map(|entry| {
            let (url, nav) = entry.rsplit_once('|')?;
            if !super::in_scope(url, &run.target_origin, &run.ignore_paths) {
                return None;
            }
            Some((url.to_string(), nav == "nav"))
        })
        .take(MAX_LINK_CHECKS)
        .collect();
    if candidates.is_empty() {
        return;
    }
    agent_activity(
        run,
        TesterRole::Technical,
        &format!("Probing {} internal links", candidates.len()),
    );

    for batch in candidates.chunks(15) {
        if ctx.expired() {
            run.checks_skipped += batch.len() as u32;
            continue;
        }
        let urls: Vec<&str> = batch.iter().map(|(url, _)| url.as_str()).collect();
        let script = format!(
            "(function(){{var urls={};window.__pcLinks=null;Promise.all(urls.map(function(u){{return fetch(u,{{redirect:'follow'}}).then(function(r){{return {{u:u,s:r.status}};}},function(){{return {{u:u,s:-1}};}});}})).then(function(rs){{window.__pcLinks=JSON.stringify(rs);}});}})();",
            serde_json::to_string(&urls).unwrap_or_else(|_| "[]".to_string()),
        );
        run_script(ctx.app, &script);
        let mut results: Option<Value> = None;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            let raw = ask(ctx.app, "JSON.stringify({done:window.__pcLinks||''})");
            if let Some(done) = raw
                .as_ref()
                .and_then(|value| value.get("done").and_then(Value::as_str))
            {
                if !done.is_empty() {
                    results = serde_json::from_str(done).ok();
                    break;
                }
            }
        }
        let Some(Value::Array(rows)) = results else {
            run.checks_skipped += batch.len() as u32;
            continue;
        };
        for row in rows {
            let url = row.get("u").and_then(Value::as_str).unwrap_or("");
            let status = row.get("s").and_then(Value::as_i64).unwrap_or(-1);
            count_check(run, TesterRole::Technical, 1);
            if status >= 400 || status == -1 {
                let nav = batch
                    .iter()
                    .find(|(candidate, _)| candidate == url)
                    .map(|(_, nav)| *nav)
                    .unwrap_or(false);
                let path = path_of(url);
                push_finding(
                    run,
                    message_code("broken-link", &path),
                    &format!(
                        "Internal link returns {}",
                        if status == -1 {
                            "a network error".to_string()
                        } else {
                            format!("HTTP {status}")
                        }
                    ),
                    if nav || status >= 500 {
                        Severity::Major
                    } else {
                        Severity::Minor
                    },
                    Category::Functionality,
                    FindingStatus::Confirmed,
                    &path,
                    TesterRole::Technical,
                    "Internal links resolve successfully.",
                    &format!(
                        "GET {url} answered {}",
                        if status == -1 {
                            "no response".to_string()
                        } else {
                            format!("status {status}")
                        }
                    ),
                    if nav {
                        "A primary navigation entry leads to a dead end."
                    } else {
                        "Users following this link hit a dead end."
                    },
                    vec![format!("Open {url}")],
                    Some("Fix or remove the dead link target.".to_string()),
                    vec![evidence("http", &path, &format!("GET {url} → {status}"))],
                );
            }
        }
    }
}

fn responsive_pass(
    ctx: &mut Ctx<'_>,
    run: &mut ProofCheckRunRecord,
    rendered_paths: &BTreeSet<String>,
    host: &EngineHost<'_>,
) {
    let sample: Vec<String> = run
        .tested_paths
        .iter()
        .filter(|path| rendered_paths.contains(*path))
        .take(RESPONSIVE_PAGE_SAMPLE)
        .cloned()
        .collect();
    if sample.is_empty() {
        set_agent(
            run,
            TesterRole::Responsive,
            AgentState::Skipped,
            "No page rendered content to measure",
        );
        return;
    }
    for (name, width, height) in VIEWPORTS {
        if ctx.expired() || (host.cancelled)() {
            set_agent(
                run,
                TesterRole::Responsive,
                AgentState::Skipped,
                "Cut off by the time limit",
            );
            return;
        }
        resize_webview(ctx.app, width, height);
        run.push_event(
            now_millis(),
            "viewport",
            &format!("Testing at {name} ({width}×{height})"),
            None,
        );
        for path in &sample {
            if ctx.expired() || (host.cancelled)() {
                break;
            }
            agent_activity(
                run,
                TesterRole::Responsive,
                &format!("Checking {path} at {name} viewport"),
            );
            (host.save)(run);
            if !navigate_and_wait(ctx.app, &format!("{}{}", run.target_origin, path)) {
                run.checks_skipped += 1;
                continue;
            }
            let Some(audit) = ask(ctx.app, RESPONSIVE_AUDIT) else {
                run.checks_skipped += 1;
                continue;
            };
            count_check(run, TesterRole::Responsive, 3);
            if audit
                .get("overflowX")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                let worst = audit
                    .get("overflowWorst")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                push_finding(
                    run,
                    format!("horizontal-overflow-{name}"),
                    &format!("Horizontal overflow at {name} width"),
                    Severity::Major,
                    Category::Responsive,
                    FindingStatus::Confirmed,
                    path,
                    TesterRole::Responsive,
                    &format!("Content fits a {width}px viewport."),
                    &format!("The document scrolls horizontally at {width}px."),
                    "Mobile and tablet users see broken, sideways-scrolling layout.",
                    vec![format!("Open {path} at {width}×{height}")],
                    Some("Constrain the offending element to the viewport width.".to_string()),
                    vec![evidence("measurement", path, worst)],
                );
            }
            if name == "mobile" {
                if let Some(tiny) = audit.get("tiny").and_then(Value::as_array) {
                    if !tiny.is_empty() {
                        let detail: Vec<String> = tiny
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect();
                        push_finding(
                            run,
                            "tiny-tap-target".to_string(),
                            "Touch targets below 24px",
                            Severity::Minor,
                            Category::Responsive,
                            FindingStatus::Confirmed,
                            path,
                            TesterRole::Responsive,
                            "Interactive elements meet the 24px minimum touch size.",
                            &format!("{} control(s) measured under 24px on a side.", detail.len()),
                            "Touch users mis-tap or cannot activate these controls.",
                            vec![format!("Open {path} at {width}×{height}")],
                            None,
                            vec![evidence("measurement", path, &detail.join("\n"))],
                        );
                    }
                }
            }
            let offscreen = audit
                .get("offscreenModal")
                .and_then(Value::as_str)
                .unwrap_or("");
            if !offscreen.is_empty() {
                push_finding(
                    run,
                    format!("modal-offscreen-{name}"),
                    &format!("A dialog extends past the {name} viewport"),
                    Severity::Major,
                    Category::Responsive,
                    FindingStatus::Confirmed,
                    path,
                    TesterRole::Responsive,
                    "Dialogs fit the viewport.",
                    &format!("A dialog's box extends beyond the {width}px viewport."),
                    "Parts of the dialog — possibly its actions — are unreachable.",
                    vec![format!("Open {path} at {width}×{height}")],
                    None,
                    vec![evidence("measurement", path, offscreen)],
                );
            }
            drain_instrumentation(ctx, run, path);
        }
    }
    set_agent(run, TesterRole::Responsive, AgentState::Complete, "Done");
}
