<!-- ovs-guide: {"title":"Sound","about":"Mixing a video's sound: levels and pan of clips, tracks and the master (set_volume, set_track, set_master), making lines equally loud (level_audio), clearer voices (set_sound), noise (remove_noise, set_sound), and what the user sees in the mixer."} -->
# Sound

You cannot hear the video. Work from numbers and from what the user says they hear, change one thing at a time, and say in
plain words what you did ("the music is 6 dB quieter now").

## Levels: a clip, a track, everything

A sound passes its clip's own volume, then its track, then the master. All are in dB: 0 is as it is, -6 about half as loud
to the ear as you would think of it, -12 clearly in the background; below -30 it is hardly there.

- **One clip:** `set_volume(item, db)`. A fade is `volumeDb` keys (`set_keys`): 0 dB at one end, -60 at the other.
- **A kind of sound:** `set_track(track, volumeDb)` for all of it at once: the music down, the narration up. It works on top
  of each clip's own volume and fades, so those stay as they are. Give each kind of sound (dialogue, music, effects) its own
  track, then one number balances the video. A video track has it too, for the sound in its clips.
- **Left and right:** `set_track(track, pan)`, -1 to 1. Leave speech and music in the middle; pan effects and ambience only
  when the picture gives a reason.
- **Everything:** `set_master(volumeDb)`. Rarely needed.
- **Lines that are not equally loud** (voices made at different times): `level_audio` first, then the track's level.

Start from the speech: level it, then set the music under it (-18 to -24 dB under is a bed, not a rival). Turning things
down is better than turning the rest up: peaks over full scale are cut off, and the user sees a red light on the meters.

## Music under speech

`set_ducking(track, by, fade, under)` makes a track get quieter by itself while others speak. OVS finds the speech in the
sound of the `under` tracks and works it out again after every edit, so move, trim and replace lines freely: no volume keys
to keep in step. Name the speech tracks in `under` (else every other track with sound counts, sound effects too).

- `by` 12 for a bed that stays audible, 18 to 24 when the words must stand alone, 6 for a light touch.
- `fade` 0.5 for talk; 0.2 for quick cuts and trailers; 1 or more for calm films.
- It works on top of the track's level: set the music for the places without speech, then let it step back.

It listens for any sound on those tracks, so music baked into a video clip's own sound keeps it down. Do not add volume keys
for the same purpose. The user sees the dip on the music clip, and has the same settings in the Sound tab.

## How loud the video is

The export is brought to one loudness: -14 LUFS (YouTube's) unless the project says otherwise, with peaks under -1 dB. So do
not raise the master to make a video "louder": the export takes it back. What counts is the balance between the tracks.
`measure_loudness()` reads the mix (LUFS and peak) before that; it is far off when a mix is -30 or quieter (noise comes up with
it) or when its peaks are near 0 while its loudness is under -20 (the export then has to hold the peaks back: turn down what
sticks out). `set_loudness(lufs)` for another place: -16 podcasts, -23 European TV; `asMixed: true` when the file goes on to
another editor.

## Cuts on the beat

`mark_beats(item)` finds the beats of the music in a clip and returns them in seconds (`beatsSec`, as the tools take them) and
as timeline frames (`beats`), with `bpm`, for as long as the clip is where it is: read them again after you move, trim or speed it up. The marks show on the clip, and the user's own
drags catch on them. Put cuts and entrances **on** a beat, never a few frames after it; for calm pieces every fourth or
eighth beat, for montages every one or two. `bpm` may be half or twice what a musician would say; the beats are right either way.

## A clearer voice, less noise

`set_sound(items | track, …)` changes how clips sound, for the ids you give or every clip of a track. It is made once per
clip on this PC (a moment for a line, longer for a long recording), with no model to download; the preview plays the same
file the render uses, and the sound stays where it was to the sample.

- `denoise` (0 to 1; "Hum and hiss" in the Sound tab): takes out steady hum and hiss (mains hum, tape hiss) that
  OVS measures in the quiet parts of the recording. 0.5 for a little, up to 1 for a lot. It takes little of a fan's low rumble, and
  cannot take out noise that comes and goes: wind, traffic, music, other voices, knocks. Leave a clean recording
  (or a voice a model made) without it.
  For those: `remove_noise`, below.
- `clean` (0 to 1): how much of what `remove_noise` made is heard. Only for clips it has done.
- `even` (0 to 1): loud and quiet words closer together. 0.5 for narration, 0.8 when the user says some words get lost.
- `clarity` (0 to 1): speech forward, less boom. 0.3 to 0.6; over that it gets sharp.
- `low`, `mid`, `high` (-12 to 12 dB): bass, middle, treble. Small steps, 2 to 4 dB: `low` -3 for a boomy room, `high` 2 for a
  dull microphone. Music that covers speech: `mid` -3 on the music.
- `pan`: the clip's own place, on top of its track's.

A recorded voice that needs help: `denoise` 0.5, `even` 0.5, `clarity` 0.4 on its track, then `level_audio`, then let the user
listen. Use the same settings on all of one speaker's clips, or the voice changes from cut to cut. 0 takes a setting off.

**Noise that comes and goes** (traffic, wind, typing, a crowd, other people): `remove_noise(items | track)`. A model does it, and
OVS brings none. When the answer is `NeedsModel`, tell the user what the tool needs, and with their yes bring one in
(`get_guide("models")`, "A model for one of OVS's tools"); never put `denoise` in its place as if it were the same. It is a job,
seconds to minutes; only what the clips play is cleaned, and never twice. Then let the user listen: words that are swallowed or a
watery voice mean less of it (`set_sound` `clean` 0.7), which costs nothing. `keep: "main voice"` only when the user wants the others' talk
gone. Longer clips afterwards: call it again, it does the missing part (a render refuses a clip that is not cleaned to its end).

The user has the same settings in the Sound tab of a clip, and the same faders in the mixer (the level meter at the timeline's right end, or Shift+M). Do not undo what they
set there unless they ask; read `volumeDb`, `pan` and `masterDb` in `get_timeline` first.
