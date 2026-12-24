# The joins

Integration tests across the app's parts, a file for each join: what one part leaves is what the next one finds.

- `import_undo.rs`: an imported VODscription's marks, the user's changes to them, and undo.
- `quit_and_queues.rs`: one quit or crash with a job in every queue, a second quit as they carry on, and each queue's order when asked in turn.
- `settle_names.rs`: clips 0.7.1 made, settled at the start, and the files and names they're handed out by, made again and deleted.
- `transcription_and_search.rs`: lines found as they come, each once when a stretch is transcribed again, a phrase across two stretches, and an empty search of a VOD transcribed in part.
- `undo_across.rs`: one history over marks, clips, edits and pastes.
