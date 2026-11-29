//! The built-in browser, and the design tool that picks elements out of it.
//!
//! The page is a real child webview rather than an iframe, because an iframe
//! of a dev server is cross-origin: FlagForge AI could show it but never inspect
//! it, and an element picker that cannot reach the page is not a feature.
//!
//! ## How the picker talks back
//!
//! FlagForge AI drives the page with `eval`, and reads its answer back through
//! `eval_with_callback`. It deliberately does *not* grant the page FlagForge AI's
//! IPC: that would hand every site you browse a callable surface into the app,
//! which is the opposite of how the rest of this codebase treats untrusted
//! input. The page cannot call FlagForge AI; FlagForge AI asks the page a question
//! and gets one JSON string back.
//!
//! Everything that comes out of that channel is treated exactly like any other
//! untrusted text — parsed defensively, size-bounded, stripped of control
//! characters, and never executed or used to resolve a path.

use serde::{Deserialize, Serialize};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Url, WebviewUrl};

/// Prefix for isolated browser tabs. These pages receive no application IPC.
pub const BROWSER_LABEL: &str = "proofstack-browser";

/// How long FlagForge AI waits for a page to answer. A page busy in a long
/// script should make the picker feel unresponsive, not hang the app.
const READ_TIMEOUT: Duration = Duration::from_millis(1_500);

/// Selection text kept from the page. Enough to identify an element and show
/// its markup; far short of letting a page push a payload through the channel.
const MAX_SNIPPET: usize = 4_000;
const MAX_SELECTOR: usize = 512;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ViewBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DesignSelection {
    /// A CSS selector for the element, as the page computed it.
    pub selector: String,
    /// The element's opening markup, truncated.
    pub snippet: String,
    /// Its visible text, truncated.
    pub text: String,
    /// The page the selection came from.
    pub url: String,
}

#[derive(Default)]
pub struct BrowserState {
    /// The last page FlagForge AI was asked to show, so a reopened dock returns
    /// to it rather than to a blank webview.
    pub active: Mutex<Option<String>>,
}

/// Records the page the dock should return to.
///
/// Recovers from a poisoned lock rather than unwrapping: a panic anywhere else
/// while this was held would otherwise disable the browser panel for the rest
/// of the process, and a remembered URL is not worth taking the app down for.
fn remember(app: &AppHandle, label: Option<String>) {
    let state = app.state::<BrowserState>();
    let mut slot = match state.active.lock() {
        Ok(slot) => slot,
        Err(poisoned) => poisoned.into_inner(),
    };
    *slot = label;
}

/// Only http(s). A `file://` URL would turn the browser into an unrestricted
/// local file reader, and the app's own scheme would let a page reach the
/// FlagForge AI UI itself.
pub fn validate_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter an address to open.".to_string());
    }
    if trimmed.len() > 2_000 {
        return Err("That address is too long.".to_string());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("That address contains characters FlagForge AI will not open.".to_string());
    }

    let lowered = trimmed.to_ascii_lowercase();
    let candidate = if lowered.starts_with("http://") || lowered.starts_with("https://") {
        trimmed.to_string()
    } else if lowered.contains("://") {
        // Any other scheme is refused by name rather than silently rewritten.
        return Err("The browser opens http and https addresses only.".to_string());
    } else {
        format!("http://{trimmed}")
    };

    Url::parse(&candidate)
        .map_err(|_| "That does not look like a web address.".to_string())
        .and_then(|parsed| match parsed.scheme() {
            "http" | "https" => Ok(parsed.to_string()),
            _ => Err("The browser opens http and https addresses only.".to_string()),
        })
}

/// The picker, as it runs inside the page.
///
/// Written as a single expression with its own scope so re-running it is
/// harmless, and so it leaves nothing behind but the listeners it removes when
/// switched off.
fn picker_script(enabled: bool) -> String {
    if !enabled {
        return r#"(function(){
  var s = window.__proofstackPicker;
  if (s) { s.off(); delete window.__proofstackPicker; }
})();"#
            .to_string();
    }

    format!(
        r#"(function(){{
  if (window.__proofstackPicker) return;

  var box = document.createElement('div');
  box.style.cssText = 'position:fixed;z-index:2147483647;pointer-events:none;' +
    'border:1px solid #e8a33d;background:rgba(232,163,61,0.12);' +
    'transition:all 60ms ease;border-radius:2px';
  var tag = document.createElement('div');
  tag.style.cssText = 'position:fixed;z-index:2147483647;pointer-events:none;' +
    'background:#0d0e10;color:#e8e9eb;border:1px solid #26282d;padding:2px 6px;' +
    'font:11px ui-monospace,monospace;border-radius:3px;white-space:nowrap';
  document.body.appendChild(box);
  document.body.appendChild(tag);

  function selectorFor(el) {{
    if (el.id) return '#' + el.id;
    var parts = [];
    var node = el;
    while (node && node.nodeType === 1 && parts.length < 6) {{
      var part = node.tagName.toLowerCase();
      if (node.classList && node.classList.length) {{
        part += '.' + Array.prototype.slice.call(node.classList, 0, 3).join('.');
      }}
      var parent = node.parentElement;
      if (parent) {{
        var same = Array.prototype.filter.call(parent.children, function (c) {{
          return c.tagName === node.tagName;
        }});
        if (same.length > 1) part += ':nth-of-type(' + (same.indexOf(node) + 1) + ')';
      }}
      parts.unshift(part);
      if (node.id) {{ parts[0] = '#' + node.id; break; }}
      node = parent;
    }}
    return parts.join(' > ');
  }}

  function draw(el) {{
    var r = el.getBoundingClientRect();
    box.style.left = r.left + 'px';
    box.style.top = r.top + 'px';
    box.style.width = r.width + 'px';
    box.style.height = r.height + 'px';
    tag.textContent = el.tagName.toLowerCase() +
      (el.classList && el.classList.length ? '.' + el.classList[0] : '') +
      '  ' + Math.round(r.width) + '×' + Math.round(r.height);
    tag.style.left = r.left + 'px';
    tag.style.top = Math.max(0, r.top - 20) + 'px';
  }}

  var current = null;
  function onMove(e) {{
    var el = e.target;
    if (!el || el.nodeType !== 1) return;
    current = el;
    draw(el);
  }}

  function onClick(e) {{
    if (!current) return;
    e.preventDefault();
    e.stopPropagation();
    // Parked on the picker for FlagForge AI to collect. The page never calls
    // out; it only leaves an answer where the next question can find it.
    window.__proofstackPicker.pending = {{
      selector: selectorFor(current),
      snippet: (current.outerHTML || '').slice(0, {snippet}),
      text: (current.innerText || '').slice(0, 400),
      url: location.href
    }};
  }}

  document.addEventListener('mousemove', onMove, true);
  document.addEventListener('click', onClick, true);

  window.__proofstackPicker = {{
    pending: null,
    off: function () {{
      document.removeEventListener('mousemove', onMove, true);
      document.removeEventListener('click', onClick, true);
      box.remove();
      tag.remove();
    }}
  }};
}})();"#,
        snippet = MAX_SNIPPET,
    )
}

fn bounded(value: &str, limit: usize) -> String {
    value
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .take(limit)
        .collect()
}

/// Reads a selection out of what the page returned, treating every field as
/// hostile.
///
/// Pure, so the parsing rules are testable without a webview: the page chooses
/// this string, and nothing in it is believed beyond "it is text".
///
/// `eval_with_callback` hands back a JSON *value*, so the payload arrives as a
/// quoted JSON string containing JSON. Both layers are parsed leniently and a
/// failure at either is simply "no selection", never an error the user has to
/// deal with.
pub fn parse_selection(raw: &str) -> Option<DesignSelection> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" || trimmed == "\"\"" {
        return None;
    }

    let outer: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let value: serde_json::Value = match outer {
        // The usual shape: a JSON string holding the picker's JSON.
        serde_json::Value::String(inner) => serde_json::from_str(&inner).ok()?,
        other => other,
    };

    let field = |name: &str, limit: usize| -> String {
        bounded(
            value.get(name).and_then(|v| v.as_str()).unwrap_or(""),
            limit,
        )
    };

    let selector = field("selector", MAX_SELECTOR);
    if selector.is_empty() {
        return None;
    }

    Some(DesignSelection {
        selector,
        snippet: field("snippet", MAX_SNIPPET),
        text: field("text", 400),
        // A page can claim any URL here; it is shown as a label and never
        // used to navigate, fetch, or resolve anything.
        url: field("url", 2_000),
    })
}

fn webview(app: &AppHandle) -> Option<tauri::Webview> {
    let state = app.state::<BrowserState>();
    let label = state
        .active
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()?;
    app.get_webview(&label)
}

fn tab_label(id: &str) -> Result<String, String> {
    if id.is_empty() || id.len() > 80 || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err("That browser tab is not valid.".into());
    }
    Ok(format!("{BROWSER_LABEL}-{id}"))
}

/// Switching tabs shows the same webview, preserving history and page state.
pub fn show(
    app: &AppHandle,
    url: &str,
    bounds: &ViewBounds,
    tab_id: Option<&str>,
    navigate: bool,
) -> Result<(), String> {
    let target = validate_url(url)?;
    let id = tab_id.unwrap_or("default");
    let label = tab_label(id)?;
    if let Some(previous) = webview(app) {
        if previous.label() != label {
            previous.hide().map_err(|e| e.to_string())?;
        }
    }
    if let Some(view) = app.get_webview(&label) {
        if navigate {
            view.navigate(
                target
                    .parse()
                    .map_err(|_| "That address could not be opened.".to_string())?,
            )
            .map_err(|error| format!("The page could not be opened: {error}"))?;
        }
        remember(app, Some(label));
        return position(app, bounds);
    }
    let window = app
        .get_window("main")
        .ok_or("The main window is not available.")?;
    let page_id = id.to_string();
    let title_id = id.to_string();
    let popup_app = app.clone();
    let builder = tauri::webview::WebviewBuilder::new(
        &label,
        WebviewUrl::External(
            target
                .parse()
                .map_err(|_| "That address could not be opened.")?,
        ),
    )
    .on_navigation(|url| matches!(url.scheme(), "http" | "https"))
    .on_page_load(move |view, payload| {
        let _ = view.app_handle().emit_to(
            "main",
            "browser-page-changed",
            serde_json::json!({ "id": page_id, "url": payload.url().as_str() }),
        );
    })
    .on_document_title_changed(move |view, title| {
        let _ = view.app_handle().emit_to(
            "main",
            "browser-page-changed",
            serde_json::json!({ "id": title_id, "title": bounded(&title, 200) }),
        );
    })
    .on_new_window(move |url, _features| {
        if matches!(url.scheme(), "http" | "https") {
            let _ = popup_app.emit_to(
                "main",
                "browser-new-tab",
                serde_json::json!({ "url": url.as_str() }),
            );
        }
        tauri::webview::NewWindowResponse::Deny
    });
    window
        .add_child(
            builder,
            LogicalPosition::new(bounds.x, bounds.y),
            LogicalSize::new(bounds.width.max(1.0), bounds.height.max(1.0)),
        )
        .map_err(|error| format!("The browser could not be opened: {error}"))?;
    remember(app, Some(label));
    Ok(())
}

pub fn position(app: &AppHandle, bounds: &ViewBounds) -> Result<(), String> {
    let Some(view) = webview(app) else {
        return Ok(());
    };
    view.show()
        .map_err(|error| format!("The browser could not be shown: {error}"))?;
    view.set_position(LogicalPosition::new(bounds.x, bounds.y))
        .map_err(|error| format!("The browser could not be moved: {error}"))?;
    view.set_size(LogicalSize::new(
        bounds.width.max(1.0),
        bounds.height.max(1.0),
    ))
    .map_err(|error| format!("The browser could not be resized: {error}"))
}

/// Takes the page off screen without destroying it.
///
/// A child webview floats above the HTML rather than being part of it, so it
/// cannot simply be hidden by CSS: switching dock tabs has to move it away, or
/// it would sit on top of the editor.
pub fn conceal(app: &AppHandle) -> Result<(), String> {
    let Some(view) = webview(app) else {
        return Ok(());
    };
    // Moving a child webview off the HTML surface prevents it covering the
    // editor, but it can still remain an active WebKit surface. Hide it at the
    // native layer as well so a page with video, canvas, or CSS animation does
    // not keep the Graphics and Media helper busy while the browser is unseen.
    view.hide()
        .map_err(|error| format!("The browser could not be hidden: {error}"))?;
    view.set_size(LogicalSize::new(1.0, 1.0))
        .map_err(|error| format!("The browser could not be hidden: {error}"))?;
    view.set_position(LogicalPosition::new(-4_000.0, -4_000.0))
        .map_err(|error| format!("The browser could not be hidden: {error}"))
}

pub fn close(app: &AppHandle, tab_id: Option<&str>) -> Result<(), String> {
    if let Some(id) = tab_id {
        let label = tab_label(id)?;
        let was_active = webview(app).is_some_and(|view| view.label() == label);
        if let Some(view) = app.get_webview(&label) {
            view.close()
                .map_err(|error| format!("The browser could not be closed: {error}"))?;
        }
        if was_active {
            remember(app, None);
        }
    } else {
        for (label, view) in app.webviews() {
            if label.starts_with(&format!("{BROWSER_LABEL}-")) {
                view.close()
                    .map_err(|error| format!("The browser could not be closed: {error}"))?;
            }
        }
        remember(app, None);
    }
    Ok(())
}

pub fn run_script(app: &AppHandle, script: &str) -> Result<(), String> {
    let Some(view) = webview(app) else {
        return Err("The browser is not open.".to_string());
    };
    view.eval(script)
        .map_err(|error| format!("The page did not respond: {error}"))
}

pub fn set_picker(app: &AppHandle, enabled: bool) -> Result<(), String> {
    run_script(app, &picker_script(enabled))
}

/// Asks the page for a pending selection and clears it in the same breath.
///
/// Polled rather than pushed: the page has no way to call FlagForge AI, so
/// FlagForge AI asks. Taking and clearing in one expression is what makes one
/// click yield exactly one selection, even if two polls overlap.
pub fn take_selection(app: &AppHandle) -> Result<Option<DesignSelection>, String> {
    let Some(view) = webview(app) else {
        return Ok(None);
    };

    let (sender, receiver) = mpsc::channel::<String>();
    view.eval_with_callback(
        "(function(){var s=window.__proofstackPicker;\
         if(!s||!s.pending)return '';var p=s.pending;s.pending=null;\
         return JSON.stringify(p);})()",
        move |result| {
            // The receiver is gone once the poll timed out. Nothing to do.
            let _ = sender.send(result);
        },
    )
    .map_err(|error| format!("The page could not be read: {error}"))?;

    match receiver.recv_timeout(READ_TIMEOUT) {
        Ok(raw) => Ok(parse_selection(&raw)),
        // A page that did not answer in time has not selected anything as far
        // as this poll is concerned; the next one will pick it up.
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests;
