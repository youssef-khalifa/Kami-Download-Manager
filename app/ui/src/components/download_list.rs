//! The download table, newest first, with keyset paging ("Show older downloads").

use leptos::prelude::*;
use leptos::task::spawn_local;
use sluice_protocol::DownloadStatus;
use sluice_protocol::ui::{DownloadView, RemoveDownload};

use crate::api;
use crate::app::Downloads;
use crate::components::format;
use crate::i18n::{error_text, progress_label, remove_label, status_text, t};

#[component]
pub fn DownloadList() -> impl IntoView {
    let downloads = expect_context::<Downloads>();
    let text = t();
    let empty = move || {
        view! {
            <p class="empty">{move || if downloads.loading.get() { text.loading } else { text.empty_list }}</p>
        }
    };

    view! {
        <section class="downloads" aria-labelledby="downloads-title">
            <h2 id="downloads-title" class="section-title">
                {text.list_title}
            </h2>
            <Show when=move || downloads.items.with(|items| !items.is_empty()) fallback=empty>
                <div class="table-frame">
                    <table class="download-table">
                        <thead>
                            <tr>
                                <th scope="col">{text.col_name}</th>
                                <th scope="col" class="numeric">
                                    {text.col_size}
                                </th>
                                <th scope="col">{text.col_progress}</th>
                                <th scope="col">{text.col_status}</th>
                                <th scope="col">{text.col_added}</th>
                                <th scope="col">
                                    <span class="visually-hidden">{text.col_actions}</span>
                                </th>
                            </tr>
                        </thead>
                        <tbody>
                            <For
                                each=move || downloads.items.get()
                                key=row_key
                                children=move |item| view! { <DownloadRow item=item /> }
                            />
                        </tbody>
                    </table>
                </div>
            </Show>
            <Show when=move || downloads.next_before_id.with(Option::is_some)>
                <button
                    type="button"
                    class="button load-more"
                    disabled=move || downloads.loading.get()
                    on:click=move |_| downloads.load_more()
                >
                    {text.load_more}
                </button>
            </Show>
        </section>
    }
}

/// A row is rebuilt when anything it shows changes.
fn row_key(item: &DownloadView) -> (i64, DownloadStatus, u64, Option<u64>, String) {
    (
        item.id,
        item.status,
        item.received_bytes,
        item.total_bytes,
        item.file_name.clone(),
    )
}

#[component]
fn DownloadRow(item: DownloadView) -> impl IntoView {
    let downloads = expect_context::<Downloads>();
    let id = item.id;
    let remove = move |_| {
        spawn_local(async move {
            match api::remove_download(&RemoveDownload {
                id,
                delete_file: false,
            })
            .await
            {
                Ok(()) => downloads.remove(id),
                Err(error) => downloads.show_error(error),
            }
        });
    };
    let percent = format::percent(item.status, item.received_bytes, item.total_bytes)
        .map(|value| format!("{value:.1}"));
    let status_detail = item.error.as_ref().map(|error| error_text(error.code));

    view! {
        <tr data-status=item.status.as_str()>
            <td class="cell-name" title=item.url.clone()>
                {item.file_name.clone()}
            </td>
            <td class="numeric">{format::size(item.received_bytes, item.total_bytes, t().size_unknown)}</td>
            <td>
                <progress class="row-progress" max="100" value=percent aria-label=progress_label(&item.file_name)></progress>
            </td>
            <td class="cell-status" title=status_detail>
                {status_text(item.status)}
            </td>
            <td>
                <time datetime=format::iso_time(item.created_at)>{format::time(item.created_at)}</time>
            </td>
            <td class="cell-actions">
                <button type="button" class="button button-quiet" aria-label=remove_label(&item.file_name) on:click=remove>
                    {t().remove}
                </button>
            </td>
        </tr>
    }
}
