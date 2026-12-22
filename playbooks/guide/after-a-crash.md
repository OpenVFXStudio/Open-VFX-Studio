<!-- ovs-guide: {"title":"After a crash","about":"What get_recovery found after OVS crashed: interrupted runs, renders and recordings, and how to finish or undo each."} -->
# After a crash

OVS saves every edit as it happens, so a crash loses no finished edit. What a crash can leave half done is a run, a render and a recording; `get_recovery` lists them (and the crash report, kept on the user's computer) and its `next` field says what to do.

- **An interrupted run** (`runs`): it has an `id`, its `description` and the `steps` it finished. Call `get_timeline` and `get_frame` to see where the project stands, compare with what the run set out to do, then either finish the remaining steps and call `end_run` with that id, or take the run back with `undo_run` (then `end_run` is not needed). If you cannot tell which the user wants, ask. Always tell the user what happened and what you did.
- **An interrupted render** (`renders`): rendering to the same `outFile` again reuses the parts already finished. Ask the user before starting it; the studio also offers a Resume button.
- **An interrupted recording** (`recordings`): a recording cut off before it was saved; what was recorded is kept in its folder (`dir`). There is no tool for it: tell the user they can put it on the timeline or delete it in OVS's recovery notice.
- **A crash report** (`crashes`): mention it to the user in one line with its file path. Reports stay on this computer; never send them anywhere.
- A run is only "interrupted" if it was begun before the crash. Runs you begin now are yours as usual.
