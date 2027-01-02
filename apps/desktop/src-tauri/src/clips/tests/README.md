# Clips' tests, by feature

- `making.rs`: making clips, one or several, of a VOD or an edit.
- `encoding.rs`: what a clip is made as, and made again as.
- `codecs.rs`: a codec the ffmpeg in use can't make.
- `queue.rs`: the order clips are made in, canceling them, their VOD removed, their place in the jobs list, and those no job has.
- `files.rs`: deleting clips and cutting them from a bar, and the files they leave.
- `drag.rs`: dragging clips out of the window.
- `handed_out.rs`: a file another app was given, which stays when its clip goes.
- `shown.rs`: Show in folder where the disk takes no hard links, so the file is copied.
- `lost.rs`: a clip whose video is gone, which keeps the file it had, off its bar too while undo can bring it back, as one of a site's VOD does.
- `held.rs`: what the files kept of deleted clips take, and deleting them from Settings.
- `marks.rs`: cuts, chapters and highlights.
