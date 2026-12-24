//! Project model of the OVS core: schema (serde mirror of `packages/project/src/schema.ts`) and the versioned,
//! lock-aware edit ops (`packages/project/src/ops.ts`), history and undo (`history.ts`), the project folder store
//! (`store.ts`) and OTIO export (`otio.ts`).
pub mod bins;
pub mod caption_look;
pub mod caption_words;
pub mod chapters;
pub mod cut_range;
pub mod cuts;
pub mod effect_page;
pub mod error;
pub mod gaps;
pub mod grade;
pub mod history;
pub mod ids;
pub mod keys;
mod names;
pub mod ops;
pub mod otio;
pub mod pick;
pub mod place;
pub mod plan;
pub mod presets;
pub mod refit;
pub mod replace;
pub mod schema;
pub mod settings;
pub mod sound;
pub mod store;
pub mod subtitles;
pub mod timeline_copy;
pub mod timemap;

pub use bins::{BIN_NAME_MAX, Bin, BinEdit, BinName, BinPut, edit_bins};
pub use caption_look::{CaptionAlign, CaptionLook, CaptionPlace, CaptionSpoken};
pub use caption_words::CaptionWord;
pub use cuts::{CutAlign, CutSettings, Transition};
pub use error::{OpError, SchemaError, codes};
pub use gaps::black_gaps;
pub use history::{
    Entry, EntrySummary, History, HistoryError, HistoryJson, HistoryRecord, NewEntry, Run, RunSide,
    UndoOutcome, UndoPlan, UndoTarget, current_versions, summarize,
};
pub use ids::{ID_PATTERN, new_id, validate_id};
pub use keys::{
    Ease, Handle, Key, Keyed, NAMED_CURVES, clip_key_frame, item_key_frame, item_uses_keys, keys_at,
};
pub use ops::{
    Actor, ActorKind, ApplyOpts, ApplyResult, AssetPatch, CommentPatch, Edge, INTERNAL_OPS,
    InversePhase, ItemPatch, Locks, MarkerPatch, NewComment, NewItem, NewMarker, Op, ProjectPatch,
    RestoreEntry, RestorePut, SequencePatch, State, Touched, TrackPatch, TransformPatch, apply,
    apply_json, holds, inverse_phase, is_internal_op, room_after, with_ids,
};
pub use otio::{OtioError, OtioOptions, file_url, to_otio};
pub use schema::{
    AdjustmentItem, Asset, AssetKind, Blend, BlurItem, BlurKind, BlurRegion, CaptionItem, Channels,
    ClipEffect, ClipItem, Color, Comment, CommentStatus, CreateProjectOpts, DEFAULT_TRANSFORM,
    FrameSize, Item, LookPin, Marker, MarkerKind, Marks, Mask, PageEffect, PresetEffect,
    PresetKind, PresetSettings, Project, Region, SceneItem, Schema, Sequence, SequenceItem,
    SettingValue, Settings, StylePin, TechniqueModelPin, TechniquePin, Track, TrackKind, Transform,
    create_project, parse_json, schema_version,
};
pub use schema::{Chroma, SHAPES_MAX, Shape, ShapeKind, ShapePoint, Steady, Vec2};
pub use store::{LoadedProject, Restored, RestoredTo, Store, StoreError};
pub use timeline_copy::{copy_sequence, copy_with_nested, empty_sequence};
pub use timemap::{SpeedMap, TimeMap};
