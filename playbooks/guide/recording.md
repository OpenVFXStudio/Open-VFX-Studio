<!-- ovs-guide: {"title": "Recording", "about": "Recording the user's screen, sound, webcam and mic for a tutorial or demo, or their voice over the video"} -->
# Recording the user's screen

Use this when the user wants a tutorial or demo made from what they do on their computer. OVS records the screen
(or one window), the computer's sound (everything the PC plays), the webcam and the microphone, and puts the
recording on the timeline. It needs the OVS desktop app.

1. **Agree on what to show.** Ask what the user will do and say, and which sources they want (screen or one window,
   computer sound, webcam, microphone).
2. `list_recording_sources` gives the screens, windows, cameras and microphones with their ids.
3. `start_recording` with those sources and a `note` saying why you record. The user allows it in the recording
   bar (unless they let agents record without asking): the answer has `waitingForUser: true`. Tell them what you will
   record and why, then wait. `get_recording` says when they answered and when it runs (a 3-second countdown
   first); `elapsedSec` is how long it has run. If they say no, `phase` is `refused`: do not ask again unasked.
4. **Never stop it early.** Wait until the user says they are done; they can also stop it themselves in the bar.
   Do not poll in a tight loop: check `get_recording` when the user speaks to you or every so often.
5. `stop_recording` waits until the files are saved and returns `result`: the assets, the tracks and clips it put on
   the timeline, and `micAsset` (the microphone alone). `keptRaw` lists sources whose file could not be converted to
   .mp4 and was kept as .mkv/.webm (it plays the same): tell the user. If the user already stopped it, `get_recording` shows
   `phase: "done"` and the same `result`. A recording keeps going if its project is closed or another is opened;
   then `result` has `waitingFor` (its project's folder) and `waitingForName` (its name) and no assets yet: the
   files stay in that project and are added to it when it opens next. Open it (`open_project`) before you edit.
   A recording belongs to the project that was open when it was asked for (`start_recording`), not to the one open
   when it stops.
6. **A voice over the video:** `start_recording(voiceAtSec: 12)` counts 3-2-1, plays the timeline from there without its
   sound, and records the microphone alone; nothing else can go with it. When the user stops, the take lies where it began.
   Again from the same place, the older take falls silent on its own track (`muted` in the result), never deleted; begun in
   the middle of one, only the part it covers does. `trim_item` takes off what comes before the first word.
7. **Then edit.** Caption the `micAsset` with the speech-to-text model (`list_models` with "speech-to-text",
   then `generate`), cut the mistakes and pauses the user agrees to, and add motion graphics (titles, call-outs
   that point at what is on the screen) with `write_scene` and `add_scene`. Look with `get_frame` before you say
   it is done.

Notes: only one recording runs at a time. The computer's sound is everything the PC plays, so ask the user to close
chat and music apps first. A screen recording is the user's private screen: record only what you said you would.
