//! "Add an address" form. Validation happens in the engine (the same checks for every entry
//! point); the form shows the engine's answer next to the field.

use leptos::prelude::*;
use leptos::task::spawn_local;
use sluice_protocol::ErrorBody;
use sluice_protocol::ui::AddDownload;

use crate::api;
use crate::app::Downloads;
use crate::i18n::{error_text, t};

#[component]
pub fn AddForm() -> impl IntoView {
    let downloads = expect_context::<Downloads>();
    let url = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let problem = RwSignal::new(None::<ErrorBody>);

    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let address = url.get_untracked().trim().to_owned();
        if address.is_empty() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        problem.set(None);
        spawn_local(async move {
            let request = AddDownload {
                url: address,
                ..Default::default()
            };
            match api::add_download(&request).await {
                Ok(view) => {
                    downloads.upsert(view);
                    url.set(String::new());
                }
                Err(error) => problem.set(Some(error)),
            }
            busy.set(false);
        });
    };

    view! {
        <form class="add-form" on:submit=submit novalidate=true>
            <label class="add-label" for="add-url">
                {t().add_label}
            </label>
            <div class="add-row">
                <input
                    id="add-url"
                    class="add-input"
                    type="url"
                    inputmode="url"
                    autocomplete="off"
                    spellcheck="false"
                    required=true
                    placeholder=t().add_placeholder
                    aria-describedby="add-error"
                    aria-invalid=move || if problem.with(Option::is_some) { "true" } else { "false" }
                    bind:value=url
                />
                <button class="button button-primary" type="submit" disabled=move || busy.get()>
                    {move || if busy.get() { t().adding } else { t().add_button }}
                </button>
            </div>
            <p id="add-error" class="field-error" aria-live="polite">
                {move || problem.get().map(|error| error_text(error.code))}
            </p>
        </form>
    }
}
