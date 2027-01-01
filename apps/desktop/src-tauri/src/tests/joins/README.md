# The joins

Integration tests across the app's parts, a file for each join: what one part leaves is what the next one finds.

- `clipboard_files.rs`: what a copy or a cut keeps of a clip's file while the clip, its VOD or the app goes, or its stretch is dragged, and which clip C then gives.
- `encoding_and_drags.rs`: what a clip or an edit is made as and where it's dragged: held back from DaVinci Resolve, made again as MOV and taken, and named by what its file is.
- `import_undo.rs`: an imported VODscription's marks, the user's changes to them, and undo.
- `quit_and_queues.rs`: one quit or crash with a job in every queue, a second quit as they carry on, and each queue's order when asked in turn.
- `received.rs`: a file dropped with no path, received into the library: played and clipped from the library's copy, erased with its VOD, and still its VOD's after a crash.
- `removed_vod.rs`: a VOD removed under an edit: the stretches kept for it, its chapters and highlights on them, the holes it plays and renders, and undo in it after.
- `settings.rs`: a setting changed reaches every queue at its next job: how clips and edits are made, how tall videos download, what transcribes, whether the file host is asked; and all of them after Reset settings.
- `settle_names.rs`: clips 0.7.1 made, settled at the start, and the files and names they're handed out by, made again and deleted.
- `transcription_and_search.rs`: lines found as they come, each once when a stretch is transcribed again, a phrase across two stretches, and an empty search of a VOD transcribed in part.
- `undo_across.rs`: one history over marks, clips, edits and pastes.
