//! The download table, newest first, with keyset paging ("Show older downloads").

use leptos::prelude::*;
use leptos::task::spawn_local;
use sluice_protocol::ui::{DownloadView, RemoveDownload};
use sluice_protocol::{DownloadStatus, StreamMedia};

use crate::api;
use crate::app::Downloads;
use crate::components::format;
use crate::i18n::{
    error_text, parts_text, progress_label, remove_label, status_text, stream_label, t,
};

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

/// What a stream row shows of its stream: the kind, then parts done and counted.
type StreamKey = (Option<StreamMedia>, u32, Option<u32>);

/// A row is rebuilt when anything it shows changes.
fn row_key(
    item: &DownloadView,
) -> (
    i64,
    DownloadStatus,
    u64,
    Option<u64>,
    String,
    Option<StreamKey>,
) {
    (
        item.id,
        item.status,
        item.received_bytes,
        item.total_bytes,
        item.file_name.clone(),
        item.stream
            .as_ref()
            .map(|stream| (stream.media, stream.parts_done, stream.parts_total)),
    )
}

/// The label next to a row's name: a stream's kind (C13). A file has none.
fn kind_label(item: &DownloadView) -> Option<&'static str> {
    item.stream
        .as_ref()
        .map(|stream| stream_label(stream.media))
}

/// "96 of 571 parts", while a stream's parts, not its bytes, tell how far it is.
fn parts_progress(item: &DownloadView) -> Option<String> {
    let stream = item.stream.as_ref()?;
    match (item.total_bytes, stream.parts_total) {
        (None, Some(total)) => Some(parts_text(stream.parts_done, total)),
        _ => None,
    }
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
    let percent = format::row_percent(&item).map(|value| format!("{value:.1}"));
    // Shown, not left in a tooltip that a keyboard never reaches.
    let reason = item
        .error
        .as_ref()
        .map(|error| view! { <span class="row-detail">{error_text(error.code)}</span> });
    // The space keeps a screen reader from running the name and the kind together.
    let kind = kind_label(&item).map(|label| view! { " " <span class="kind-label">{label}</span> });
    let parts = parts_progress(&item).map(|text| view! { <span class="row-parts">{text}</span> });

    view! {
        <tr data-status=item.status.as_str()>
            <td class="cell-name" title=item.url.clone()>
                {item.file_name.clone()}
                {kind}
            </td>
            <td class="numeric">{format::size(item.received_bytes, item.total_bytes, t().size_unknown)}</td>
            <td>
                <progress class="row-progress" max="100" value=percent aria-label=progress_label(&item.file_name)></progress>
                {parts}
            </td>
            <td class="cell-status">
                {status_text(item.status)}
                {reason}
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

#[cfg(test)]
mod tests {
    use super::*;
    use sluice_protocol::ui::StreamView;
    use sluice_protocol::{DownloadSource, StreamKind, StreamMedia};

    fn stream(
        media: Option<StreamMedia>,
        parts_done: u32,
        parts_total: Option<u32>,
    ) -> DownloadView {
        DownloadView {
            id: 7,
            url: "https://cdn.example.org/talk/master.m3u8".into(),
            file_name: "Talk (1080p).mp4".into(),
            save_dir: r"C:\Downloads".into(),
            status: DownloadStatus::Active,
            source: DownloadSource::Browser,
            browser: None,
            queue_id: Some(1),
            total_bytes: None,
            received_bytes: 3 * 1024 * 1024,
            error: None,
            created_at: 1,
            completed_at: None,
            stream: Some(StreamView {
                kind: StreamKind::Hls,
                media,
                quality: Some("1080p".into()),
                parts_done,
                parts_total,
            }),
        }
    }

    fn file() -> DownloadView {
        DownloadView {
            stream: None,
            ..stream(None, 0, None)
        }
    }

    #[test]
    fn a_stream_row_shows_its_kind_next_to_its_name() {
        assert_eq!(
            kind_label(&stream(Some(StreamMedia::Video), 0, None)),
            Some("Video stream")
        );
        assert_eq!(
            kind_label(&stream(Some(StreamMedia::Audio), 0, None)),
            Some("Audio stream")
        );
        assert_eq!(kind_label(&stream(None, 0, None)), Some("Stream"));
        assert_eq!(kind_label(&file()), None);
    }

    #[test]
    fn parts_3_of_12_draw_25_percent() {
        let item = stream(Some(StreamMedia::Video), 3, Some(12));
        assert_eq!(format::row_percent(&item), Some(25.0));
        assert_eq!(parts_progress(&item).as_deref(), Some("3 of 12 parts"));
    }

    #[test]
    fn a_stream_has_no_bar_until_its_parts_are_counted() {
        let mut item = stream(None, 0, None);
        assert_eq!(
            format::row_percent(&item),
            None,
            "busy while it reads its manifests"
        );
        assert_eq!(parts_progress(&item), None);
        item.status = DownloadStatus::Queued;
        assert_eq!(
            format::row_percent(&item),
            Some(0.0),
            "a waiting row never looks busy"
        );
    }

    #[test]
    fn once_its_output_exists_a_stream_counts_bytes() {
        let mut item = stream(Some(StreamMedia::Video), 3, Some(12));
        item.total_bytes = Some(1000);
        item.received_bytes = 500;
        assert_eq!(format::row_percent(&item), Some(50.0));
        assert_eq!(parts_progress(&item), None);

        let mut file = file();
        file.total_bytes = Some(200);
        file.received_bytes = 50;
        assert_eq!(format::row_percent(&file), Some(25.0));
        assert_eq!(parts_progress(&file), None);
    }

    #[test]
    fn a_row_is_rebuilt_when_its_parts_or_its_kind_change() {
        let before = stream(None, 3, Some(12));
        let changed = [
            stream(None, 4, Some(12)),
            stream(None, 3, Some(13)),
            stream(None, 3, None),
            stream(Some(StreamMedia::Video), 3, Some(12)),
            file(),
        ];
        for after in changed {
            assert_ne!(row_key(&before), row_key(&after), "{:?}", after.stream);
        }
    }
}
