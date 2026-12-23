<!-- ovs-guide: {"title":"Captions and text","about":"Caption items on the timeline (add_caption) and caption or text scenes: word-by-word social captions, kinetic text, typewriters, fitting text, safe areas, Korean and other scripts."} -->
# Captions and text

**Caption items** (`add_caption(text, startSec, durationSec)`) are plain subtitles on a caption track: use them for
speech the user wants subtitled, one or two lines at a time, each on screen while it is said. `generate` with a
speech-to-text model (`list_models("speech-to-text")`) makes them from the audio of a clip that is on the timeline.
Which model to advise when the user has not named one: Cohere Transcribe 2 for Japanese and English (fewer wrong characters and closer
word times than Whisper in our tries, half the graphics memory); Whisper for Korean (as good, and with other voices behind the speaker Cohere left
whole sentences out), for every other language and when the language is not known. This is advice: a model that is installed will do, and you install another only when the user wants it.
Do it after the cutting: each clip of the file (trimmed, cut in pieces, sped up) gets the words it plays then. One that plays
backwards gets none; the job's `note` says so. `sequence` puts them on another sequence than the main one, `clips` (item ids) only under
some of the clips.
Keep them all on one caption track: `add_caption` without `track` does, and refuses where one is already. A second track is for
a second text at the same time (another language, another speaker): captions shown together stand over each other by themselves,
the first track's in their place; one whose look has `dx` or `dy` stays where it was put.
**Many lines, or how they look**: `set_captions` writes, changes and deletes any number of lines in one edit, and sets the
look of the whole track (`look`) or of one line (`lines[].look`): font, size, weight, colours, outline, box, shadow, place,
width, align. A track with a look is drawn the same in the preview and the render, and long lines wrap (Korean between
words); one without a look keeps the plain text of older projects. Change a look rather than writing a scene for subtitles.

**Subtitle files** (.srt, .vtt): `set_captions({file})` brings one in as captions, on a track of its own (`atSec`: where its time 0
lies). Use it for a file the user names or a transcript another program made; never retype its lines. `sure: false` in the
answer means the file is old and its letters were guessed: when `first` is not real words, undo and give `encoding`. Out:
`render` with `subtitles: true` puts `video.srt` beside `video.mp4`, `export_captions(path)` writes the file alone. When the
user wants subtitles to switch on and off (YouTube, players), offer the file, and hide the caption track
(`set_track` with `hidden: true`) if the words should not also be in the picture.

**The word being said** (short-video style) is part of a look: `look: {spoken: "color" | "box" | "size", spokenColor?, reveal?}`; with
`reveal` each word appears when it is said. Big and heavy reads best (`size` 72 to 110 at 1080p, `weight` 800, `outline` 7), a few
words a line. It needs to know when each word is said. Captions made by `generate` with a speech model know it. For lines that
do not: `generate({model, inputs, wordsOf: "<caption track id>"})` with a speech model that is installed listens again and leaves
the texts as they are; or give the times yourself, `lines: [{item, words: [{text: "This", startSec: 1.2, endSec: 1.4}, …]}]` (the
pieces make the line's text: spaces go with the word after them, and languages without spaces need none); or `words: "even"` shares
the line's time out by the length of the words, close enough for short lines. Splits, trims, moves and new texts keep the times.

**Finding what somebody said**: `list_assets({said: "open the door"})` finds the words in every file of the project and answers the
file, when they are said, the sentence, and `inSec`/`outSec` for `add_clip`: the whole sentence, cutting no word. Use it before
reading transcripts or listening again. One phrase at a time, as it was said; not a topic. Files under `withoutWords` have not been
listened to: `generate({model, inputs, wordsOf: "file"})` does that and puts nothing on the timeline.

**Titles and texts**: start from a text template, not from an empty file. `add_scene({ example: "text-headline.html", props:
{ title: "…" }, track, startSec, durationSec })` copies it into the project and puts it on the timeline; the user can then
change every field in the studio. `text-plain` (words anywhere), `text-headline`, `text-lower-third` (name and role),
`text-chapter` (a full card), `text-hook` (the first words of a short video), `text-tag` (place and time), `text-quote`.
`get_scene_example` lists each one's `fields`. They fit any frame size and Korean.
A scene of your own gets the same controls when its first line has `fields`: `<!-- ovs-example: {"title": "…", "about": "…",
"durationSec": 4, "props": {…}, "fields": [{"name": "title", "label": "Title", "kind": "text", "lines": 2}]} -->`; kinds:
text, number (min, max, step, unit), color, toggle, font, choice (options: value, label), place. Words in other languages go in
`"i18n": {"es": {"title": "…", "props": {…}, "labels": {"title": "Título"}, "options": {"<field>": {"<value>": "…"}}}}`. Mark the element that shows a
text with `data-text="<prop>"`: a double click on it in the picture edits it there.

**Captions no look can draw** (words flying in, two or three at a time on their own path) are a scene: start from
`captions-social.html` and give it word timings as props (`{"words": [["This", 0], ["is", 0.25], …]}`, seconds from
the scene's start; take them from the transcript). Show two or three words at a time, big (90–120 px at 1080p), with a
dark outline (`-webkit-text-stroke` with `paint-order: stroke fill`) so they read over any footage; keep them in the
lower third and inside the safe area.

**Text in motion.** `kinetic-text.html` (word by word with `ovs.splitWords` and `ovs.staggerProgress`),
`typewriter.html` (`ovs.typeOn`), `title-card.html`, `lower-third.html`, `quote-card.html`, `end-card.html`.
`ovs.splitLetters` keeps emoji and Hangul syllables whole.

**Fit and place.** `ovs.fitText(text, { width, height }, { family, weight, maxSize })` gives the largest size that fits a
box (long names, translated text); `ovs.safeArea(ovs.width, ovs.height, 'title')` gives the rectangle text should stay
in (5% in from each edge). Leave room for the platform's own buttons in vertical video (bottom 20%, right 15%).

**Fonts.** System fonts are always there ("Segoe UI", Arial; for Korean "Malgun Gothic"). A web font works over https
(`<link href="https://fonts.googleapis.com/css2?family=Noto+Sans+KR:wght@700&display=block" rel="stylesheet">`); the
frame waits for it. A font file in the project: `@font-face { src: url(...) }` with `ovs.asset` set from script, or a
relative URL in a folder scene.
