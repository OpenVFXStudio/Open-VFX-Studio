//! Public op types: the wire [`Op`] enum, its payloads, actors, state and apply options/results.
use std::collections::HashMap;
use std::sync::Arc;

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::caption_look::CaptionLook;
use crate::caption_words::CaptionWord;
use crate::cuts::Transition;
use crate::keys::Keyed;
use crate::schema::{
    Asset, Blend, BlurKind, BlurRegion, ClipEffect, Color, Comment, CommentStatus, FrameSize, Item,
    LookPin, Marker, MarkerKind, Project, Region, Sequence, TechniquePin, TrackKind, num,
};

// --- public types --------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActorKind {
    Human,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Actor {
    pub kind: ActorKind,
    pub name: String,
}

/// itemId -> lock holder.
pub type Locks = HashMap<String, Actor>;

/// itemId -> version after the batch, for every item the batch changed or created (deleted items omitted).
pub type Touched = IndexMap<String, i64>;

/// The project and its sequences. Sequence order is the TS `Map` insertion order.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub project: Project,
    pub sequences: IndexMap<String, Sequence>,
}

impl State {
    pub fn new(project: Project, sequences: Vec<Sequence>) -> Self {
        State {
            project,
            sequences: sequences.into_iter().map(|s| (s.id.clone(), s)).collect(),
        }
    }

    /// The size of the picture of sequence `id` (one that is not there: the project's).
    pub fn frame_of(&self, id: &str) -> FrameSize {
        let s = self.sequences.get(id);
        s.map_or_else(|| self.project.size(), |s| self.project.frame_of(s))
    }

    /// The state as sequence `id` is shown and exported: where it has a size of its own, that is the project's.
    pub fn shaped(self: &Arc<Self>, id: &str) -> Arc<Self> {
        let size = self.frame_of(id);
        if size == self.project.size() {
            return self.clone();
        }
        let mut to = Self::clone(self);
        (to.project.width, to.project.height) = (size.width, size.height);
        Arc::new(to)
    }
}

/// An item to add: an item without `version`, `id` optional (generated when absent or null).
pub type NewItem = Map<String, Value>;

/// Partial transform, merged into the current one. Numbers may be keyed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_x: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_y: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_left: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_right: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_top: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_bottom: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_x: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_y: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip_x: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip_y: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<Blend>,
}

/// A present field is `Some`, JSON null inside it `None`: absent, null and a value stay three different things.
fn some_or_null<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// `setItem` patch. Allowed keys: clip `volumeDb`/`transform`/`color`/`effects` and the speed fields, scene
/// `transform`/`props`, caption `text`/`style`/`look`/`words`, blur `region`/`kind`/`strength`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_db: Option<Keyed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<TransformPatch>,
    /// Merged into a clip's colour block; `Some(None)` (JSON null) removes the block.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub color: Option<Option<Color>>,
    /// Replaces a clip's effects list (presets and pages).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<Vec<ClipEffect>>,
    /// Replaces the scene's props.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub props: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Replaces a caption's or a caption track's look; `Some(None)` (JSON null) removes it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub look: Option<Option<CaptionLook>>,
    /// A caption's words with their times; `Some(None)` (JSON null) removes them. A new `text` alone keeps the times of
    /// the words that stay in it ([`crate::caption_words::retext`]).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub words: Option<Option<Vec<CaptionWord>>>,
    /// A blur item's rectangle, kind and strength.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<BlurRegion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<BlurKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "num::ser_opt"
    )]
    pub strength: Option<f64>,
    /// A clip's speed fields ([`crate::timemap`], `ClipItem::try_with_speed`); `Some(None)` (JSON null) removes one,
    /// and a null `speed` removes all four.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub speed: Option<Option<Keyed>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub speed_from: Option<Option<i64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub speed_cut: Option<Option<i64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub duration: Option<Option<i64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub smooth: Option<Option<bool>>,
    /// The transition on the cut at a clip's or scene's end, replaced as a whole; null removes it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub transition: Option<Option<Transition>>,
    /// A clip's or scene's fades, in frames; null removes one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub fade_in: Option<Option<i64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub fade_out: Option<Option<i64>>,
    /// Fades of a clip's sound alone, in frames; null removes one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub sound_fade_in: Option<Option<i64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub sound_fade_out: Option<Option<i64>>,
}

/// `setTrack` patch: `muted` is the track's off switch (hidden for video and caption tracks, muted for audio). At least
/// one field; false (`locked`, `solo`), true (`ripple`) and null (`Some(None)`) are stored as absent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solo: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ripple: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub height: Option<Option<i64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub color: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub group: Option<Option<String>>,
    /// Its strip in the mixer: decibels, and -1 (left) to 1 (right); 0 is stored as absent.
    #[serde(
        default,
        rename = "volumeDb",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub volume_db: Option<Option<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub pan: Option<Option<f64>>,
    /// It steps back while other tracks speak: the whole of it, or null for not.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub duck: Option<Option<crate::sound::Duck>>,
    /// Replaces a caption's or a caption track's look; `Some(None)` (JSON null) removes it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub look: Option<Option<CaptionLook>>,
}

/// `setMarker` patch: at least one field; a null colour (`Some(None)`) removes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MarkerKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_or_null"
    )]
    pub color: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewMarker {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub at: i64,
    pub label: String,
    pub kind: MarkerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl From<Marker> for NewMarker {
    fn from(m: Marker) -> Self {
        NewMarker {
            id: Some(m.id),
            at: m.at,
            label: m.label,
            kind: m.kind,
            color: m.color,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewComment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub at: i64,
    pub region: Option<Region>,
    pub drawing: Option<String>,
    pub item_ids: Vec<String>,
    pub text: String,
    pub screenshot: Option<String>,
    pub author: String,
    pub status: CommentStatus,
    pub resolution: Option<String>,
    pub created_at: String,
}

impl From<Comment> for NewComment {
    fn from(c: Comment) -> Self {
        NewComment {
            id: Some(c.id),
            at: c.at,
            region: c.region,
            drawing: c.drawing,
            item_ids: c.item_ids,
            text: c.text,
            screenshot: c.screenshot,
            author: c.author,
            status: c.status,
            resolution: c.resolution,
            created_at: c.created_at,
        }
    }
}

fn some_option<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// `setComment` patch: `at` moves it (a comment follows a ripple), `resolution: Some(None)` sets it to null.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<CommentStatus>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "some_option"
    )]
    pub resolution: Option<Option<String>>,
}

/// `setAsset` patch: any asset fields except `id`.
pub type AssetPatch = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestorePut {
    pub track: String,
    pub item: Item,
}

/// One `restoreItems` entry: without `put` deletes the item; `put` without `expect` re-creates a deleted one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestoreEntry {
    pub sequence: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub put: Option<RestorePut>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Start,
    End,
}

/// The wire op, tagged by `op`. The ops from `restoreItems` on are internal (R15), and so are `index` (R19; moveTrack's
/// is public), `after` and `before`: the tracks that stood beside this one, written by inverses. Undo puts a track
/// beside the first of them that is still there, and at `index` when neither is, so it finds its place after others were
/// moved or removed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Op {
    AddTrack {
        sequence: String,
        kind: TrackKind,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// More of the new track's fields, as setTrack takes them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        patch: Option<Box<TrackPatch>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
    },
    AddItem {
        sequence: String,
        track: String,
        item: NewItem,
    },
    /// Sets a track's fields: off (hidden / muted), name, locked, solo, ripple, height, colour, group.
    SetTrack {
        sequence: String,
        track: String,
        patch: Box<TrackPatch>,
    },
    /// Sets the sequence's master fader, in decibels; 0 and null are stored as absent.
    SetMaster {
        sequence: String,
        volume_db: Option<f64>,
    },
    /// The loudness of the export in LUFS; null leaves the mix as loud as it is.
    SetLoudness {
        lufs: Option<f64>,
    },
    /// Moves a track to `index` in the sequence's tracks as they are after the move (past the end = the end).
    MoveTrack {
        sequence: String,
        track: String,
        index: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
    },
    /// Removes a track and the items on it; with `items` (id → version) only when each item on it is one of those, at
    /// that version.
    RemoveTrack {
        sequence: String,
        track: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        items: Option<std::collections::BTreeMap<String, i64>>,
    },
    MoveItem {
        sequence: String,
        item: String,
        start: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        track: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<i64>,
    },
    TrimItem {
        sequence: String,
        item: String,
        edge: Edge,
        to: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<i64>,
    },
    SplitItem {
        sequence: String,
        item: String,
        at: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        right_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<i64>,
    },
    DeleteItem {
        sequence: String,
        item: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<i64>,
    },
    SetItem {
        sequence: String,
        item: String,
        patch: Box<ItemPatch>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<i64>,
    },
    AddMarker {
        sequence: String,
        marker: NewMarker,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
    },
    SetMarker {
        sequence: String,
        marker: String,
        patch: MarkerPatch,
    },
    RemoveMarker {
        sequence: String,
        marker: String,
    },
    AddComment {
        sequence: String,
        comment: NewComment,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
    },
    SetComment {
        sequence: String,
        comment: String,
        patch: CommentPatch,
    },
    AddAsset {
        asset: Asset,
    },
    SetAsset {
        asset: String,
        patch: AssetPatch,
    },
    /// Pins (or re-pins) a look's version, family version and variants in this project.
    SetLookPin {
        look: String,
        pin: LookPin,
    },
    /// Drops a look's pin; an unknown look is a no-op.
    RemoveLookPin {
        look: String,
    },
    /// Pins (or re-pins) a technique's version and models in this project.
    SetTechniquePin {
        technique: String,
        pin: TechniquePin,
    },
    /// Drops a technique's pin; an unknown technique is a no-op.
    RemoveTechniquePin {
        technique: String,
    },
    /// Pins (or re-pins) the one style this project is made in, at a version.
    SetStylePin {
        style: String,
        version: u32,
    },
    /// Drops the style pin; with none set it is a no-op.
    RemoveStylePin,
    /// Makes, renames and removes the media library's folders and moves files between them (`crate::bins`).
    EditBins(crate::bins::BinEdit),
    /// Changes the project's size (what is placed goes on filling the frame as it did, `crate::refit`) or, while
    /// nothing stands at a frame, its frame rate.
    SetProject {
        patch: ProjectPatch,
        /// The size a video is shown at where its asset has another; the core fills it in.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pictures: Option<crate::refit::PictureSizes>,
        /// Written by inverses: the size only, since the items go back by themselves.
        #[serde(rename = "asIs", default, skip_serializing_if = "std::ops::Not::not")]
        as_is: bool,
        /// Written by inverses: the length in frames each file had at the rate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        durations: Option<IndexMap<String, i64>>,
    },
    AddSequence {
        sequence: Sequence,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
        /// Written by inverses: the sequence was the main one, and is again.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        main: bool,
    },
    /// The name and the own size of a sequence. A size fits what is on it into the new frame as `setProject` does, on
    /// every sequence that lies in it or holds it: they have one size.
    SetSequence {
        sequence: String,
        patch: SequencePatch,
        /// As in `setProject`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pictures: Option<crate::refit::PictureSizes>,
        /// Written by inverses: this sequence's size and nothing else.
        #[serde(rename = "asIs", default, skip_serializing_if = "std::ops::Not::not")]
        as_is: bool,
    },
    /// Atomically sets several items back to snapshots (see [`RestoreEntry`]). Versions are never taken from
    /// the op (R14/R17): an existing item gets current+1, a re-created one snapshot+1.
    RestoreItems {
        items: Vec<RestoreEntry>,
    },
    RemoveComment {
        sequence: String,
        comment: String,
    },
    RemoveAsset {
        asset: String,
    },
    RemoveSequence {
        sequence: String,
    },
}

/// `setSequence` patch: at least one field.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SequencePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `Some(None)` (null): the project's size again.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::schema::present"
    )]
    pub size: Option<Option<FrameSize>>,
}

/// `setProject` patch: at least one field.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::schema::num::ser_opt"
    )]
    pub fps: Option<f64>,
}

/// Op names only History undo may apply (R15).
pub const INTERNAL_OPS: [&str; 4] = [
    "restoreItems",
    "removeComment",
    "removeAsset",
    "removeSequence",
];

/// R15: inverse-only ops.
pub fn is_internal_op(op: &Op) -> bool {
    matches!(
        op,
        Op::RestoreItems { .. }
            | Op::RemoveComment { .. }
            | Op::RemoveAsset { .. }
            | Op::RemoveSequence { .. }
    )
}

/// Which side of an undo's single `restoreItems` a non-item inverse op belongs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InversePhase {
    Before,
    After,
}

/// Ops that take away context items may sit on run after items are restored; the rest before.
pub fn inverse_phase(op: &Op) -> InversePhase {
    match op {
        Op::RemoveTrack { .. } | Op::RemoveAsset { .. } | Op::RemoveSequence { .. } => {
            InversePhase::After
        }
        _ => InversePhase::Before,
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ApplyOpts<'a> {
    /// Active item locks; `None` = no locks.
    pub locks: Option<&'a Locks>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApplyResult {
    pub inverse: Vec<Op>,
    pub touched: Touched,
    /// Sequences changed, added or removed by the batch, in first-touched order.
    pub dirty_sequences: Vec<String>,
}
