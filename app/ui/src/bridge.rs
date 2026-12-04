//! The only code that touches `window.__TAURI__` (`withGlobalTauri` in tauri.conf.json).
//! Values cross as JSON text, so the serde types of `sluice-protocol` are the one definition
//! on both sides. Outside Tauri, an in-memory stand-in answers instead (`mock`).

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sluice_protocol::ErrorBody;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch, js_namespace = ["window", "__TAURI__", "core"], js_name = invoke)]
    async fn tauri_invoke(command: &str, args: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(catch, js_namespace = ["window", "__TAURI__", "event"], js_name = listen)]
    async fn tauri_listen(
        event: &str,
        handler: &Closure<dyn FnMut(JsValue)>,
    ) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = console, js_name = warn)]
    fn console_warn(message: &str);
}

/// True inside the Sluice window; false in an ordinary browser.
pub fn in_tauri() -> bool {
    js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("__TAURI__"))
        .is_ok_and(|value| !value.is_undefined() && !value.is_null())
}

/// Calls a command that takes one argument, `req` (API design, response conventions).
pub async fn invoke<Req: Serialize, Res: DeserializeOwned>(
    command: &str,
    req: &Req,
) -> Result<Res, ErrorBody> {
    let req = serde_json::to_value(req).map_err(|error| ErrorBody::internal(error.to_string()))?;
    call(command, Some(req)).await
}

/// Calls a command that takes no argument.
pub async fn invoke_bare<Res: DeserializeOwned>(command: &str) -> Result<Res, ErrorBody> {
    call(command, None).await
}

async fn call<Res: DeserializeOwned>(command: &str, req: Option<Value>) -> Result<Res, ErrorBody> {
    let reply = if in_tauri() {
        let args = match req {
            Some(req) => json!({ "req": req }),
            None => json!({}),
        };
        let args = js_sys::JSON::parse(&args.to_string())
            .map_err(|_| ErrorBody::internal("arguments are not JSON"))?;
        match tauri_invoke(command, args).await {
            Ok(value) => to_json(&value)?,
            Err(rejection) => return Err(error_from(&rejection)),
        }
    } else {
        mock::invoke(command, req.unwrap_or(Value::Null))?
    };
    serde_json::from_value(reply)
        .map_err(|error| ErrorBody::internal(format!("unexpected reply to {command}: {error}")))
}

/// Subscribes for the life of the page (the window is destroyed on close, so nothing has to
/// unsubscribe).
pub async fn listen<T, F>(event: &'static str, on_event: F) -> Result<(), ErrorBody>
where
    T: DeserializeOwned + 'static,
    F: Fn(T) + 'static,
{
    let deliver = move |payload: Value| match serde_json::from_value::<T>(payload) {
        Ok(payload) => on_event(payload),
        Err(error) => console_warn(&format!("ignored a malformed {event} event: {error}")),
    };
    if !in_tauri() {
        mock::listen(event, Box::new(deliver));
        return Ok(());
    }
    let handler = Closure::<dyn FnMut(JsValue)>::new(move |raw: JsValue| {
        let payload =
            js_sys::Reflect::get(&raw, &JsValue::from_str("payload")).unwrap_or(JsValue::NULL);
        match to_json(&payload) {
            Ok(payload) => deliver(payload),
            Err(error) => console_warn(&error.message),
        }
    });
    tauri_listen(event, &handler)
        .await
        .map_err(|rejection| error_from(&rejection))?;
    handler.forget();
    Ok(())
}

fn to_json(value: &JsValue) -> Result<Value, ErrorBody> {
    if value.is_undefined() || value.is_null() {
        return Ok(Value::Null);
    }
    let text: String = js_sys::JSON::stringify(value)
        .map_err(|_| ErrorBody::internal("reply is not JSON"))?
        .into();
    serde_json::from_str(&text).map_err(|error| ErrorBody::internal(error.to_string()))
}

/// Commands reject with an `ErrorBody`; Tauri itself rejects with a plain string (for
/// example a command the window is not allowed to call).
fn error_from(rejection: &JsValue) -> ErrorBody {
    if let Some(text) = rejection.as_string() {
        return ErrorBody::internal(text);
    }
    to_json(rejection)
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_else(|| ErrorBody::internal("the app rejected the request"))
}

/// An in-memory app for `trunk serve` in an ordinary browser: same commands, same events,
/// same validation helpers, nothing stored.
mod mock {
    use std::cell::RefCell;

    use serde::Serialize;
    use serde::de::DeserializeOwned;
    use serde_json::Value;
    use sluice_protocol::ui::{
        AddDownload, AppInfo, DownloadPage, DownloadRef, DownloadView, DownloadsChanged,
        ListDownloads, RemoveDownload, command, event,
    };
    use sluice_protocol::validate::check_url;
    use sluice_protocol::{
        DownloadSource, DownloadStatus, ErrorBody, ErrorCode, Settings, SettingsPatch, StartMode,
    };

    type Listener = Box<dyn Fn(Value)>;
    type Events = Vec<(&'static str, Value)>;

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State::new());
        static LISTENERS: RefCell<Vec<(&'static str, std::rc::Rc<Listener>)>> = const { RefCell::new(Vec::new()) };
    }

    struct State {
        downloads: Vec<DownloadView>,
        next_id: i64,
        settings: Settings,
    }

    impl State {
        fn new() -> Self {
            Self {
                downloads: Vec::new(),
                next_id: 1,
                settings: Settings {
                    download_dir: r"C:\Downloads".into(),
                    ..Settings::default()
                },
            }
        }

        fn handle(&mut self, name: &str, req: Value) -> Result<(Value, Events), ErrorBody> {
            match name {
                command::LIST_DOWNLOADS => reply(self.list(&parse::<ListDownloads>(req)?)?),
                command::GET_DOWNLOAD => {
                    let req = parse::<DownloadRef>(req)?;
                    reply(self.find(req.id)?.clone())
                }
                command::ADD_DOWNLOAD => {
                    let view = self.add(parse::<AddDownload>(req)?)?;
                    let changed = DownloadsChanged {
                        upserted: vec![view.clone()],
                        ..Default::default()
                    };
                    Ok((
                        to_value(&view)?,
                        vec![(event::DOWNLOADS_CHANGED, to_value(&changed)?)],
                    ))
                }
                command::REMOVE_DOWNLOAD => {
                    let req = parse::<RemoveDownload>(req)?;
                    self.find(req.id)?;
                    self.downloads.retain(|item| item.id != req.id);
                    let changed = DownloadsChanged {
                        removed: vec![req.id],
                        ..Default::default()
                    };
                    Ok((
                        Value::Null,
                        vec![(event::DOWNLOADS_CHANGED, to_value(&changed)?)],
                    ))
                }
                command::GET_SETTINGS => reply(self.settings.clone()),
                command::UPDATE_SETTINGS => {
                    let next = self.settings.apply(&parse::<SettingsPatch>(req)?);
                    next.validate()?;
                    self.settings = next.clone();
                    Ok((
                        to_value(&next)?,
                        vec![(event::SETTINGS_CHANGED, to_value(&next)?)],
                    ))
                }
                command::APP_INFO => reply(AppInfo {
                    version: env!("CARGO_PKG_VERSION").into(),
                    data_dir: "(browser preview)".into(),
                    pipe_name: "(none)".into(),
                    browsers_connected: 0,
                }),
                other => Err(ErrorBody::new(
                    ErrorCode::UnknownType,
                    format!("unknown command {other}"),
                )),
            }
        }

        fn list(&self, req: &ListDownloads) -> Result<DownloadPage, ErrorBody> {
            let limit = req.limit()? as usize;
            let mut matching: Vec<DownloadView> = self
                .downloads
                .iter()
                .rev()
                .filter(|item| req.statuses.is_empty() || req.statuses.contains(&item.status))
                .filter(|item| req.before_id.is_none_or(|before| item.id < before))
                .take(limit + 1)
                .cloned()
                .collect();
            let next_before_id = if matching.len() > limit {
                matching.truncate(limit);
                matching.last().map(|item| item.id)
            } else {
                None
            };
            Ok(DownloadPage {
                items: matching,
                next_before_id,
            })
        }

        fn find(&self, id: i64) -> Result<&DownloadView, ErrorBody> {
            self.downloads
                .iter()
                .find(|item| item.id == id)
                .ok_or_else(|| {
                    ErrorBody::new(ErrorCode::NotFound, format!("download {id} not found"))
                        .with_field("id")
                })
        }

        fn add(&mut self, req: AddDownload) -> Result<DownloadView, ErrorBody> {
            let url = check_url("url", &req.url)?;
            let file_name = req
                .file_name
                .filter(|name| !name.trim().is_empty())
                .or_else(|| {
                    url.path_segments()
                        .and_then(|mut parts| parts.next_back())
                        .map(str::to_owned)
                })
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "download".into());
            let id = self.next_id;
            self.next_id += 1;
            let view = DownloadView {
                id,
                url: url.to_string(),
                file_name,
                save_dir: req
                    .save_dir
                    .unwrap_or_else(|| self.settings.download_dir.clone()),
                status: if req.start == StartMode::Paused {
                    DownloadStatus::Paused
                } else {
                    DownloadStatus::Queued
                },
                source: DownloadSource::Manual,
                browser: None,
                queue_id: (req.start == StartMode::Queue).then_some(1),
                total_bytes: None,
                received_bytes: 0,
                error: None,
                created_at: js_sys::Date::now() as i64,
                completed_at: None,
                stream: None,
            };
            self.downloads.push(view.clone());
            Ok(view)
        }
    }

    pub fn invoke(name: &str, req: Value) -> Result<Value, ErrorBody> {
        let (reply, events) = STATE.with_borrow_mut(|state| state.handle(name, req))?;
        for (name, payload) in events {
            emit(name, &payload);
        }
        Ok(reply)
    }

    pub fn listen(name: &'static str, listener: Listener) {
        LISTENERS.with_borrow_mut(|listeners| listeners.push((name, std::rc::Rc::new(listener))));
    }

    fn emit(name: &str, payload: &Value) {
        let matching: Vec<_> = LISTENERS.with_borrow(|listeners| {
            listeners
                .iter()
                .filter(|(listened, _)| *listened == name)
                .map(|(_, listener)| std::rc::Rc::clone(listener))
                .collect()
        });
        for listener in matching {
            listener(payload.clone());
        }
    }

    fn parse<T: DeserializeOwned>(req: Value) -> Result<T, ErrorBody> {
        serde_json::from_value(req).map_err(|error| ErrorBody::invalid("req", error.to_string()))
    }

    fn to_value<T: Serialize>(value: &T) -> Result<Value, ErrorBody> {
        serde_json::to_value(value).map_err(|error| ErrorBody::internal(error.to_string()))
    }

    fn reply<T: Serialize>(value: T) -> Result<(Value, Events), ErrorBody> {
        Ok((to_value(&value)?, Vec::new()))
    }
}
