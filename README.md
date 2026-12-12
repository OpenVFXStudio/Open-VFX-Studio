<p align="center">
  <img src="apps/desktop/assets/icon.png" alt="Open VFX Studio" width="128">
</p>

<h1 align="center">Open VFX Studio (OVS)</h1>

<p align="center">
  AI video, VFX and music, made with <b>your own agent</b> and <b>open-source models</b>.
</p>

<p align="center">
  <a href="https://github.com/OpenVFXStudio/Open-VFX-Studio/releases/latest"><b>Download for Windows</b></a> ·
  <a href="https://openvfxstudio.com">Website</a> ·
  <a href="https://youtu.be/Vl-5X4CAQ8o">Intro video</a> ·
  Public beta (v0.1.0)
</p>

<p align="center">
  <a href="https://youtu.be/Vl-5X4CAQ8o"><img src="https://img.youtube.com/vi/Vl-5X4CAQ8o/maxresdefault.jpg" alt="Watch the intro video" width="720"></a>
</p>

Open VFX Studio is a free, open-source video editor you and your coding agent work in together. OVS has no AI of its
own: it works with the agent you already use (Claude Code, Codex, Gemini or a local LLM, on your own subscription or
API key). Your agent edits the project with the same tools you have while you watch and edit the same timeline, and
the pictures, video, music and voices come from open-source AI models running on your own graphics card, so there is
no price per picture or per second of video.

The intro video above was made in OVS itself.

## What it does

- **Ask your agent.** Tell it what you want in plain words, or ask how anything in OVS works. Watch every step it
  takes, stop it at any time, and undo everything it did in one click.
- **A real video editor.** Import footage, cut, move, add captions from the speech, blur names and chat in game clips,
  and render on your PC. When something looks wrong, draw on the frame: your comment goes to the agent.
- **Motion graphics.** Titles, charts, 3D and Lottie animations, written by your agent as code and placed on the
  timeline next to your footage.
- **Local AI models.** A model library that tells you which models run on this PC before you download anything.
  Install with one click, no terminal, no Python. Any other Hugging Face model, your agent can bring in.
- **Visual effects.** Click a person and a mask follows them through the clip; replace the background, remove an
  object, or put the subject in front of your titles.
- **More control without node graphs.** LoRAs and ControlNets, a recipe kept with every picture, saved looks,
  techniques and styles you can reuse in any project.
- **Recording.** Screen, the computer's sound, webcam and microphone, straight into your project.

## Get started

**You need:** Windows 10 or 11 and an NVIDIA graphics card for the local models. macOS, Linux, Apple silicon, AMD
Radeon, Intel Arc and PCs with no graphics card are coming.

1. **Download** `Open-VFX-Studio-Setup-<version>.exe` from the
   [latest release](https://github.com/OpenVFXStudio/Open-VFX-Studio/releases/latest) and run it. It installs for
   your user only; no administrator needed. The installer is not signed yet (see
   [Code signing policy](#code-signing-policy)), so Windows may say "Windows protected your PC": choose
   **More info**, then **Run anyway**.
2. **Open OVS.** On first start it downloads its own FFmpeg. Models download when you first use them, into your
   `.ovs` folder; video models are several GB.
3. **Connect your agent** in the **Agent** tab:
   - **Claude Code**: OVS runs it for you; sign in once with your Claude account (your plan covers it) or use an API
     key.
   - **Codex**: sign in with your ChatGPT account, or use an OpenAI API key.
   - **Claude Code desktop app**: keep talking to Claude in its own app; it edits the project open in OVS.
   - **Another agent**: any agent that speaks ACP (for example `gemini --experimental-acp`), or any MCP client.
4. **Ask for something**, for example: "Add a 3-second title 'Launch day' at the start." The edit appears live on your
   timeline.

OVS keeps itself up to date: it downloads a new version in the background and tells you when to restart. Turn on
**Get beta versions** in Settings to try new features early.

## Free and open source, for good

Every Open VFX Studio product is open source, and none of them is sold. There is no fee, royalty or revenue share on
anything you make with them: what you make is yours. The work is kept going by supporters.

**Who makes it.** Open VFX Studio is made by **Josh Cho** ([LinkedIn](https://www.linkedin.com/in/josh-cho-731620158),
[GitHub](https://github.com/joshcho96)), in the [OpenVFXStudio](https://github.com/OpenVFXStudio) organization.

Ideas, questions and bug reports are welcome as [issues](https://github.com/OpenVFXStudio/Open-VFX-Studio/issues).
Building from source and how the code is laid out: [CONTRIBUTING.md](CONTRIBUTING.md).

## Download

The Windows installer is on the [Releases](https://github.com/OpenVFXStudio/Open-VFX-Studio/releases) page (public
beta). The installed app updates itself from the same page.

### Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org) (applied for; until it is granted the installer is unsigned).

- Committers and reviewers: [Josh Cho](https://github.com/joshcho96)
- Approvers: [Josh Cho](https://github.com/joshcho96)

Only installers built by this repository's release workflow from a tagged commit are signed.

**Privacy.** OVS sends no usage data. It connects to the internet only to check this repository for app updates and
to download what it needs: the models and add-ons you pick, and its own FFmpeg and Python runtime. Your agent may
connect to its own service as you set it up.

## License

Open VFX Studio is licensed under the **GNU Affero General Public License v3.0 only** (AGPL-3.0-only); see
`LICENSE`. You may use, study, change and share it. If you distribute OVS, or a changed version of it, or let people
use a changed version over a network, you must make its complete source available to them under the same licence.

There is no separate commercial licence: AGPL-3.0-only is the only licence, for everyone.

Contributions: OVS does not accept code from outside; issues, ideas and bug reports are welcome (see
[CONTRIBUTING.md](CONTRIBUTING.md)).

## How it is run

Open VFX Studio is run as an agent-driven company: AI agents do the company's work, and the aim is for every role,
chief executive, technology, marketing and finance, to be done by agents. Today Josh does the technology role with
them, and hands more over as the agents get better.
