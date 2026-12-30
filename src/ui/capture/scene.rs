//! What lies on the bench in each state of the controller.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::SharedString;

use super::View;
use crate::{
    app::{
        desktop::Desktop,
        excerpt::Excerpt,
        landing::Landing,
        state::{Abilities, Latest, Preview, ShortcutSlot, UiState, Work},
    },
    ui::{
        lifetime::LinkState,
        widgets::{
            bench::{Aim, Exhibit, Invitation, Scene, Travel},
            place::Place,
        },
        words::{self, COMPUTER},
    },
};

/// What the empty bench asks for, here and at the end of the setup.
///
/// In a narrow bench its last word does not stand alone.
pub(in crate::ui) const fn invitation(abilities: Abilities) -> &'static str {
    if abilities.knows_windows {
        "Capture a region or\u{a0}window"
    } else {
        "Capture a\u{a0}region"
    }
}

/// Describe the bench. `aim` is what the key under the pointer would take.
pub(super) fn scene(desktop: &Desktop, aim: Option<Aim>) -> Scene {
    let state = &desktop.state;

    match View::of(state) {
        View::Idle => idle(desktop, aim),
        View::Working => working(desktop),
        View::Result => result(state),
    }
}

/// The empty bench. The setup ends with it, because this page follows.
pub(in crate::ui) fn idle(desktop: &Desktop, aim: Option<Aim>) -> Scene {
    let can_upload = desktop.state.settings.uploader_ready;
    let invitation = Invitation {
        title: invitation(desktop.state.abilities).into(),
        shortcut: words::shortcut(desktop, ShortcutSlot::Region),
        detail: if let Some(missing) = super::deck::missing_destination(desktop) {
            // A click would do nothing either.
            missing
        } else if can_upload {
            let host = words::host(desktop.config());

            format!("Click here, or drop a file to upload it to {host}").into()
        } else {
            format!("Click here to start. Captures stay on this {COMPUTER}.").into()
        },
    };
    let is_pressable = super::deck::capture_refusal(desktop).is_none();

    Scene {
        identity: "idle".into(),
        exhibit: Exhibit::Idle {
            invitation,
            aim,
            goes_to: Place::of_new_captures(desktop.config()),
            layout: Arc::clone(&desktop.state.layout),
        },
        travel: Travel::Here,
        file: None,
        playtime: None,
        is_pressable,
        label: "Your displays".into(),
    }
}

/// The bench while a new capture is on its way.
fn working(desktop: &Desktop) -> Scene {
    let state = &desktop.state;
    let landing = state
        .landing
        .as_ref()
        .filter(|landing| !landing.has_arrived());
    let chosen = landing.and_then(chosen);
    let (exhibit, travel) = match &state.work {
        Work::Recording(recording) => (
            Exhibit::Recording {
                still: landing.and_then(Landing::picture).cloned(),
                extent: recording.size,
            },
            Travel::Here,
        ),

        Work::Encoding => (
            chosen.unwrap_or_else(|| {
                live("Finishing the recording", "Long recordings take a moment.")
            }),
            Travel::Here,
        ),

        Work::Uploading(upload) => {
            let exhibit = chosen.or_else(|| copied(state)).unwrap_or_else(|| {
                live(
                    "Uploading",
                    "It appears here with its link when it is done.",
                )
            });

            (exhibit, Travel::Sending(upload.progress))
        }

        // What was chosen is known, even if its file is not written yet.
        _ => (chosen.unwrap_or(Exhibit::Awaited), Travel::Here),
    };

    Scene {
        identity: landing.map_or_else(|| "job".into(), identity),
        exhibit,
        travel,
        file: None,
        playtime: None,
        is_pressable: false,
        label: words::safe(&state.status.headline),
    }
}

/// The text from the clipboard that is on its way.
fn copied(state: &UiState) -> Option<Exhibit> {
    let file = state.job_file.as_ref()?;

    Some(Exhibit::File {
        name: words::safe(&file.name),
        detail: "".into(),
        excerpt: Some(file.excerpt.as_ref()?.text()),
    })
}

/// What was chosen, until its file can be shown.
fn chosen(landing: &Landing) -> Option<Exhibit> {
    let picture = landing.picture()?.clone();

    Some(if landing.is_exact() {
        Exhibit::Picture(picture)
    } else {
        Exhibit::Recording {
            still: Some(picture),
            extent: None,
        }
    })
}

/// A chosen region keeps its place on the bench when it becomes a file.
fn identity(landing: &Landing) -> SharedString {
    format!("region/{}", landing.serial()).into()
}

fn live(title: &str, detail: &str) -> Exhibit {
    Exhibit::Live {
        title: title.to_owned().into(),
        detail: detail.to_owned().into(),
    }
}

fn result(state: &UiState) -> Scene {
    let Latest {
        receipt,
        preview,
        playtime,
        excerpt,
        ..
    } = &state.latest;
    let name = words::safe(&receipt.display_name());
    let has_file = !receipt.local_path.is_empty();
    let landing = state
        .landing
        .as_ref()
        .filter(|landing| landing.has_arrived());
    let chosen = || landing.and_then(chosen);
    let file = |detail| Exhibit::File {
        name: name.clone(),
        detail,
        excerpt: excerpt.as_ref().map(Excerpt::text),
    };
    let exhibit = match preview {
        Preview::Ready(picture) => Exhibit::Picture(picture.clone()),

        Preview::Loading => chosen().unwrap_or(Exhibit::Awaited),

        Preview::Unsupported(detail) | Preview::Unavailable(detail) => {
            chosen().unwrap_or_else(|| file(words::safe(detail)))
        }

        Preview::Empty => chosen().unwrap_or_else(|| {
            // The readout tells more about a file that was here.
            file(if has_file || state.latest.has_lost_its_file() {
                "".into()
            } else {
                format!("Not on this {COMPUTER}").into()
            })
        }),
    };
    let playtime = playtime.or_else(|| preview.picture()?.playtime);

    Scene {
        // The same file keeps its place on the bench when it gets a link.
        identity: if let Some(landing) = landing {
            identity(landing)
        } else if has_file {
            receipt.local_path.clone().into()
        } else {
            // Its record can be removed while the result stays.
            format!("{}/{}", receipt.created_at, receipt.link).into()
        },
        exhibit,
        travel: travel(state),
        file: has_file.then(|| PathBuf::from(&receipt.local_path)),
        playtime: playtime.filter(|_| has_file),
        is_pressable: false,
        label: name,
    }
}

fn travel(state: &UiState) -> Travel {
    let receipt = &state.latest.receipt;
    let link = LinkState::of_receipt(receipt);

    match &state.work {
        Work::Uploading(upload) if state.is_uploading_latest() => Travel::Sending(upload.progress),
        _ if link.works() => Travel::Public,
        _ if state.latest.receipt.upload_failure.is_some() => Travel::Failed,
        _ => Travel::Here,
    }
}

#[cfg(all(test, feature = "driver"))]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::app::{
        picture_file::Picture,
        shell::testing::LoneDesktop,
        state::{Receipt, RecordingWork, UploadWork},
    };

    /// The bench before the file of a region is there, and after each of these steps.
    fn scenes(steps: &[fn(&mut LoneDesktop)]) -> Vec<Scene> {
        let mut lone = LoneDesktop::new();

        lone.choose_region(Picture::sample(32, 24));
        let mut scenes = vec![scene(lone.desktop(), None)];

        for step in steps {
            step(&mut lone);
            scenes.push(scene(lone.desktop(), None));
        }

        // An empty bench would blink, and another identity would take the measure once more.
        for scene in &scenes {
            assert_eq!(scene.identity, scenes[0].identity);
        }

        scenes
    }

    fn shows_picture(scene: &Scene) -> bool {
        matches!(scene.exhibit, Exhibit::Picture(_))
    }

    #[test]
    fn a_saved_region_never_leaves_the_bench_empty() {
        let scenes = scenes(&[LoneDesktop::save_region, LoneDesktop::read_region]);
        let [saving, saved, read] = scenes.as_slice() else {
            panic!("expected three scenes, found {scenes:?}");
        };

        assert!(scenes.iter().all(shows_picture), "{scenes:?}");
        assert!(saving.file.is_none());
        assert!(saved.file.is_some());
        assert_eq!(read.travel, Travel::Here);
    }

    #[test]
    fn a_recorded_region_stays_on_the_bench_until_it_can_be_played() {
        const SIZE: (u32, u32) = (32, 24);

        let scenes = scenes(&[
            |lone| {
                lone.desktop().state.work = Work::Recording(RecordingWork {
                    started: Instant::now(),
                    limit: Duration::from_secs(60),
                    size: Some(SIZE),
                    uploads: false,
                });
            },
            |lone| lone.desktop().state.work = Work::Encoding,
            |lone| {
                lone.save_region();
                lone.desktop().state.latest.playtime = Some(Duration::from_secs(7));
            },
        ]);
        let [_, recording, encoding, recorded] = scenes.as_slice() else {
            panic!("expected four scenes, found {scenes:?}");
        };

        assert!(matches!(
            recording.exhibit,
            Exhibit::Recording {
                still: Some(_),
                extent: Some(SIZE),
            }
        ));
        assert!(recording.playtime.is_none());
        assert!(shows_picture(encoding) && shows_picture(recorded));
        assert_eq!(recorded.playtime, Some(Duration::from_secs(7)));
    }

    #[test]
    fn a_region_stays_on_the_bench_through_its_upload() {
        let scenes = scenes(&[
            LoneDesktop::send_region,
            |lone| {
                lone.desktop().state.work = Work::Uploading(UploadWork {
                    progress: 0.4,
                    ..UploadWork::default()
                });
            },
            LoneDesktop::publish_region,
            LoneDesktop::read_region,
        ]);
        let [saving, ready, sending, published, read] = scenes.as_slice() else {
            panic!("expected five scenes, found {scenes:?}");
        };

        assert!(scenes.iter().all(shows_picture), "{scenes:?}");
        // The file can be dragged out while it travels.
        assert!(saving.file.is_none());
        assert!(ready.file.is_some());
        assert_eq!(ready.travel, Travel::Sending(0.));
        assert_eq!(sending.travel, Travel::Sending(0.4));
        assert_eq!(published.travel, Travel::Public);
        assert_eq!(read.travel, Travel::Public);
    }

    #[test]
    fn a_region_that_was_read_before_its_answer_is_only_read_again() {
        let scenes = scenes(&[
            LoneDesktop::send_region,
            LoneDesktop::read_region,
            LoneDesktop::publish_region,
            LoneDesktop::read_region,
        ]);

        // The bench keeps the picture of the same capture while its file is read again.
        assert!(matches!(scenes[3].exhibit, Exhibit::Awaited));
        assert!(shows_picture(&scenes[2]) && shows_picture(&scenes[4]));
    }

    /// Another identity would take the measure once more, and scroll the readout to its start.
    #[test]
    fn a_result_without_a_file_stays_as_it_is_when_its_record_is_removed() {
        let mut lone = LoneDesktop::new();

        lone.desktop().state.latest.receipt = Receipt {
            entry_id: 7,
            created_at: 9,
            link: "https://files.example/region.png".to_owned(),
            ..Receipt::default()
        };
        let before = scene(lone.desktop(), None).identity;

        lone.desktop().state.latest.receipt.entry_id = 0;
        assert_eq!(scene(lone.desktop(), None).identity, before);
    }
}
