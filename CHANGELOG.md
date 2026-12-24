# Changelog

What changed in each release, for people who use VODscribe. The entry for the version being released is also the release notes in `latest.json` (`scripts/release.py` reads it), so write it for them, not for developers. The newest release is first; a version still being worked on is marked "(unreleased)". An entry opens with two or three plain sentences on what's new, as you'd tell a friend, then its changes. Each change opens with a headline of six words or fewer (eight when a feature's name takes two), a plain statement ending in a full stop with no colon, dash or parenthesis, then one sentence of detail (a second only for a key, a menu name or a limit). A change goes beside the others about the same part of the app (the player and its timeline, clips and the editor, the transcript and search, chat, chapters, highlights and VODscriptions, the library, settings and privacy, the website), the bigger first, and the fixes under the closing "Fixes:" are grouped the same way.

## 0.7.4 (unreleased)

- Delete video works during a transcription. The transcription stops first, in Delete all videos too.
- Removing a VOD ends its transcription. As with Delete video, what's transcribed so far is kept, even where an edit uses it.
- Remove takes every row picked. With several VODs or edits picked in the library, the trash button or right-click menu of one removes them all and says how many.
- Unfinished work resumes after a restart. Video downloads carry on where a quit or a crash stopped them, edits being rendered and the footage they need start again, and files received whole from other apps are added.
- Unfinished work resumes in the order asked. Resume and Retry put a job last.
- The GPU add-on carries on after a restart. It shows in the jobs list with Cancel.
- A partly downloaded GPU add-on can be removed. After a download that failed, Settings shows how much is there and downloads the rest.
- The downloader's cache stays with VODscribe. What yt-dlp keeps between downloads is in VODscribe's own folder, where Repair clears it.
- Libraries needing a newer VODscribe stay closed. When a later version changes yours in a way this one could spoil, this one says so and leaves it alone.
- Packages can turn off update checks. Settings then says where that copy's updates come from.
- Delete all VODscribe data at once. The button in Settings › Help lists what goes, and video files you added from your computer stay.
- Fixes:
  - Marks can't go past the end. A cut, chapter or highlight placed or moved past the end of a video is refused, as one before its start already was.
  - Closing the player no longer stalls. Closing a VOD or switching to another while a timeline thumbnail loaded froze the window briefly, about a quarter second on some videos.
  - Paused seeks show the new time. Moving the playhead of a paused video could leave the time by Play at the frame before, or take it back there for a moment on a busy computer.
  - Play works after a failed download. On sites without a player here, such as Dailymotion or Vimeo, a VOD stayed a black box once its download failed or was stopped, its video was deleted, or a transcript line was clicked before Play.
  - Full screen ends with its video. Where a download failed as it played in full screen, Escape and F couldn't leave it.
  - Downloaded VODs without a length play. One whose site gives no length said it plays once it's in, and didn't.
  - A finished download keeps your place. As a YouTube, Twitch or Kick VOD's video came in, the player could jump back to a line clicked earlier and start playing.
  - Play works while a player loads. On YouTube, Twitch and Kick, Play or Space pressed after a click on the timeline, before the site's player was there, did nothing.
  - Space pauses a file while it opens. Pressed right after a search result or a line opened a file or a kept video, it did nothing, and the video played on.
  - Play tries again after an error. After a file whose drive was unplugged, or a Kick VOD that didn't load, it did nothing until the VOD was opened again.
  - Delete video doesn't load the site. With the VOD open, YouTube's, Twitch's or Kick's player loaded though Play wasn't pressed.
  - Clips use the video just downloaded. A clip made from a VOD that had played as it downloaded still asked before downloading.
  - A held key acts once. Held a moment too long, Space, K, F, F11, Shift+C and Shift+M went on and off over and over.
  - The volume slider returns the keys. Once it was dragged, Space and the other keys did nothing and the arrows changed the volume, even after a click on the timeline.
  - The new last frame is right. Dragging a piece's end in the editor could show the frame after it, the first one cut away.
  - Stretches carry over a site's player. Alt-dragged (Option-dragged on a Mac) from the timeline of a YouTube, Twitch or Kick VOD, a stretch stopped where the pointer met the player.
  - Shift and the wheel pan on a Mac. Over the timeline zoomed in, a mouse's wheel turned with Shift held did nothing.
  - Zooming out stays where you're looking. With a VOD playing and the timeline zoomed in and panned away, a notch of the wheel jumped back to the playhead.
  - A zoomed timeline follows after Back. A VOD come back to with Back or Forward let the playhead run out of view.
  - A clip's underline stays on the timeline. Zoomed in on a long clip, its line ran across the library and the pane beside the player.
  - A selection's edges can't meet. Dragged onto the other's frame, an edge left a stretch of nothing, which couldn't be clipped, cut or deleted.
  - Only edges in view can be dragged. On an edit's timeline zoomed in, pressing near its end moved a piece's edge out of sight, and turning the wheel with an edge held made it leap.
  - The timeline's tip follows the pointer better. A long title hung over the library, a deleted highlight's stayed up, and it showed under menus and dialogs.
  - The zoomed waveform lines up with cuts. Zoomed in, sounds were drawn up to a tenth of a second late, and the waveform moved in steps as you panned.
  - Chapters aren't removed so easily. Dragged along the timeline, one pulled some 30 pixels up from its lane was removed at the release, as a cut is at 60.
  - Right-clicking the transcript's strip scrolls nothing. The transcript jumped there, then followed the pointer over the strip until a click.
  - Pieces move past an open group. With a group's pieces shown one by one, Ctrl+← (⌘← on a Mac) moved a piece after it later or not at all, and a drag could land it places off.
  - A layer's eye tells whether it's drawn. Past the three shown at once, a layer looked shown, and pressing its eye changed nothing on the timeline.
  - Timeline drags no longer leap ahead. Zoomed in, a drag near the timeline's right end jumped nearly a whole view with every move, and a cut or chapter could land far from where you let go.
  - Late sound stays with its picture. Sound that starts after the picture, as in some recordings, or has a part missing was heard early from there on, until the next seek.
  - Phone videos show upright. The player and the timeline's thumbnails showed a video filmed upright on its side, and an edit starting with one was rendered wide.
  - Huge windows no longer crash VODscribe. A picture more than 8192 pixels wide or tall, as in a window across several 4K monitors, closed it.
  - Driver updates no longer freeze video. On Windows, once the graphics driver had restarted, the player showed one still, with the sound going on, until VODscribe was started again.
  - Drag pictures show the right frame. The picture of a stretch dragged from a .ts file could be from seconds later.
  - Deleted videos play black in edits. Where a piece's video was gone or still coming, the last picture stayed on the screen.
  - Unmuting brings back your volume. After the volume was dragged down to 0, it went to full, or took two presses.
  - Paused YouTube seeks stay paused. Moving the playhead of a YouTube VOD not played yet, or at its end, started it, with sound.
  - Slow YouTube players keep their time. One that took over ten seconds to load played with the playhead, and cuts made then, at the start.
  - Kick VODs open where asked. One opened part way in showed 0:00, and the transcript its start, until the video loaded.
  - Closed Twitch clips stop loading. One closed while it loaded went on downloading to its end.
  - A stalled Kick VOD plays again. When its video stopped loading, as on a lost connection, the picture stayed black or frozen until another VOD was opened. It now says so, and Play tries again.
  - Messages show in full screen. A clip that couldn't be made, or a deleted piece's Undo, was hidden behind the player.
  - Speed and captions buttons take Enter. After their menu, held open, was closed with Escape, Enter on them did nothing until they were clicked.
  - Twitch clip links promise no time. Pointing at the time beside a clip's title, it said it copies a link to this moment, which a clip's link can't be.
  - A row's links follow the playhead. For the VOD that's open, the right-click menu's Open on its site and Copy link went to the start.
  - Fetched video shows the right frame. Seeks, thumbnails, clips and edits in a downloaded stretch of a YouTube, Twitch or Kick VOD could be late.
  - H.265 seeks show the right frame. In many H.265 videos, some of the app's own clips among them, a seek or step could show a frame up to a few later, and a clip could miss its first ones.
  - Videos added at launch keep thumbnails. A video added in the first moments after VODscribe started could lose the thumbnails shown when scrubbing its timeline.
  - Newly fetched video gets its thumbnails. Video that came in while a VOD's other thumbnails were being made had none until you pointed at it again.
  - Thumbnails come first for what's playing. A VOD played while another's thumbnails waited for the playing to stop had none on its timeline until then.
  - Chapters in removed stretches still show. A chapter whose start was taken out of an edit with Remove now starts where the next piece begins.
  - Deleting fetched video spares unfinished clips. A clip being made or waiting its turn could fail, for good if its site no longer had the VOD.
  - Clips keep their first chapter. In an edit, clipping or copying from a piece's first frame could leave out the chapter or highlight there.
  - Old edits' hidden jumps become splits. Lines struck out in 0.4 are taken out of the edit, its piece split there, so each part can be moved and trimmed.
  - Transcripts keep time past missing sound. In a video whose sound starts late or has a part missing, lines and the waveform came early from there on; Transcribe again puts the lines right.
  - Transcript lines no longer vanish mid-transcription. Lines written while the whole transcript was being read could disappear until the next progress step.
  - Unfinished searches no longer close VODscribe. One with OR or AND right before a closing bracket did, as when the word between them was deleted to type another.
  - Search finds Korean, Greek and emoji. In Japanese and Chinese, a word is found only where a run without spaces begins.
  - Results stay under their own search. While the next one ran, the last one's results were shown for the new words, or as if from the VOD just opened.
  - Searches say what they couldn't cover. With all VODs searched, those partly transcribed weren't mentioned, and a search of the audio alone said chat was searched.
  - Within takes what you type. A number typed in the search filter could be read in seconds with min beside it.
  - Names in search work by keyboard. In the filter's From whom, ↑, ↓ and Enter choose one.
  - Long searches stay in the window. Typed with a filter, a long phrase ran out of the line that says how it was read.
  - Search results always show. The list could fail to appear when two matches began in the same transcript line.
  - A zero window finds nothing. A search with within:0 runs and finds nothing, instead of asking for a length of time.
  - Escape keeps the search's words. In the search box it emptied the box and left the results, and the words couldn't be cleared.
  - Stopping a render keeps the last one. An edit rendered before showed as not rendered, without its video to drag out or show, until it was rendered again.
  - Stop ends a render asked twice. An edit asked to render again while it rendered went on after Stop, and its last video was replaced.
  - Renders fetch pieces added meanwhile. A piece put in an edit while its render was downloading video failed the render.
  - Stop works on an open clip. Stopped in the editor, a clip kept showing as being made until it was changed or VODscribe restarted.
  - The editor sees a clip finish. Opened while it was being made, a clip still showed as rendering once it was done.
  - Edits asked again show as rendering. An edit asked to render again just as a render of it ended showed as done while it waited its turn.
  - Rendered edits show changed chapters. With a chapter added, renamed, moved or removed, an edit still said rendered until something else in it changed or it was opened again.
  - One-piece edits go by their title. Dragged out or shown in its folder, such an edit's video was named for its VOD and range instead.
  - Pills show a clip's whole length. A clip of several pieces in a VOD's clip bar showed the first one's only.
  - Picked clips keep their changes. A clip changed in the editor, put in an edit from a VOD's clip bar with others or with A, went in without its changes.
  - Marks on a join stay put. In an edit, a cut, chapter or highlight put on a piece's first frame could go to the piece before and not show, or be refused.
  - Undo doesn't change which piece trims. After an undo in an edit, the , and . keys could trim another piece than the one whose edge was selected.
  - Opening another edit pauses the first. One playing went on until the other was open, and for good if that couldn't be opened.
  - Opened clips always have a player. A clip opened in the editor while the library was busy could stay black, with its keys and buttons dead.
  - Edits being opened aren't called empty. One said so until it was read, with the captions of the edit before on it.
  - An edit's waveform follows its pieces. With many it drifted off them, and a long video still being read left all of them without one.
  - Edits that can't play take keys. Where the player can't be shown, an edit's timeline keys did nothing, though its buttons worked.
  - Moved chapters no longer jump back. In a clip of several pieces open in the editor, one moved with , or . held could go back a few frames.
  - Pasted stretches bring chapters once. One cut out of an edit and pasted back, or put in twice, doubled its chapters and highlights, in the rendered video too.
  - Late pastes leave other clips picked. Opening another VOD or edit before a paste finished lost the clips picked there.
  - Undo removes a new edit too. An edit made with New edit, or by a drop on Make new edit, stayed in the library, empty, once what was put in it was undone.
  - Pasted edits have their latest changes. An edit changed since it was rendered, copied in the library and pasted on a clip bar, became a clip of its old video.
  - Cutting leaves what you select next. A clip picked, or a stretch selected with I and O, just after Ctrl+X (⌘X) was let go, and a stretch cut just before opening another VOD or edit stayed in its edit.
  - Delete after Ctrl+X takes nothing more. Pressed right after cutting in an edit (⌘X on a Mac), it also removed the piece at the playhead.
  - Quick cuts take the right footage. Ctrl+X (⌘X), Delete, Split or Clip pressed before a cut in an edit finished could act on the wrong stretch.
  - Stretches dropped on clip bars stay. In an edit, one whose clip was just cut, or one dragged out of the window and back, wasn't there once let go.
  - Dragging keeps a clip you cut. A drag of the stretch it was made of deleted it and its file before you could paste.
  - C finds the clip you pasted. After Ctrl+X (⌘X) and Ctrl+V (⌘V), C on that stretch brought back the one you cut as well.
  - Single frames can be removed. In an edit, one frame at 30 fps, or two at 60, stayed when removed, though the cuts around it went.
  - Drops land where you drop them. After the last piece of an opened clip was removed from an edit, what was dropped or moved next went one place off.
  - Clips don't wait for whole videos. A clip of a VOD whose video was downloading was made only once all of it was in; now its part is enough.
  - Quick changes to edits all show. Of two made at once, the timeline could show the edit as it was before the second.
  - Quick presses each move a piece. Ctrl+→ (⌘→) pressed twice quickly in an edit could move the piece at the playhead once.
  - Opened clips copy the right stretches. With a clip open in the editor, Ctrl+C (⌘C) or a drag of stretches picked took other footage, and Ctrl+X (⌘X) cut nothing.
  - Large libraries take new VODs quickly. With thousands of VODs, adding one froze the window.
  - Double-clicking a VOD opens it. The second click closed it again.
  - Clicks beside row buttons pick too. With Ctrl or Shift held (⌘ or Shift on a Mac), they opened the row and let go of what was picked.
  - Arrow keys follow a clicked VOD. On a Mac, ↑ and ↓ did nothing after a click on a VOD's title.
  - Library errors can be dismissed. A long list of files that couldn't be added pushed the VODs out of the window, and one error took another's place.
  - Failed drops show without the library. With it hidden, a file or link dropped on the window that couldn't be added said nothing.
  - Canceled adds no longer open. A file canceled while it was being read opened once it was in the library.
  - An unread library isn't called empty. When your VODs couldn't be read at start, VODscribe said there were none; it now says why, with Try again.
  - Rows say what VODs wait for. A file on this computer said Waiting to download, and a partly transcribed VOD began as Transcribed 0:00.
  - Clips from .ts files keep their picture. A clip or edit made from one could have no picture at first, or none at all.
  - Empty clips are no longer made. A clip or edit from a gap in a .ts recording says there's nothing there.
  - Edit pieces keep their length. A piece ending where a screen recording's picture stood still could run on, its last frame held, before the next one.
  - Dragged clips keep their real format. A clip still being made as you switched between MP4 and MOV could land under the other's name, and DaVinci Resolve could be given an MP4.
  - Dragging a pill takes that clip. With two clips of the same stretch in a VOD's clip bar, one of them changed in the editor, the later one dragged out gave the other's file.
  - Clips dragged back land where dropped. On a Retina Mac or a scaled Linux screen, one dragged out of the window and back wasn't put where the pointer was.
  - Drops work after dragging clips out. Files and links dropped on the window were ignored while a clip dragged into another app was still being made or copied.
  - Clips of deleted videos stay. Changing a clip whose video was deleted or moved could replace its file with black and silence; it now says the video is gone and keeps the clip from before.
  - Clips deleted while finishing leave nothing. A clip deleted just as its file was finished kept that file in the library's folder for good.
  - Replaced files go after a crash. A crash just as a clip or edit was made again could leave its old file in the library's folder for good.
  - Failed copies in Dolphin leave nothing. A clip whose copy into a folder was cut short, by a full disk or by quitting, left a hidden file there.
  - A crash no longer mislabels videos. A crash just as a clip or edit was finished could show it as changed since when it wasn't, or as up to date when it wasn't.
  - Paused requests show their whole waveform. A request paused or failed after its audio came showed levels only up to where it stopped.
  - VODscribe starts on a newer library. A library a later version changed no longer keeps it from opening, and it says what doesn't work.
  - Unreadable settings are kept, not overwritten. A damaged settings file is set aside beside your library, one that can't be read for now stays where it is, and VODscribe says so.
  - Unreadable layers are kept, not overwritten. Timeline layers that can't be read are set aside beside your library, and VODscribe says so.
  - Holding Backspace spares a layer's words. In the Timeline panel, held to clear a word being typed, it went on to delete those saved.
  - VODscribe starts with a damaged library. Damage past the start of the library's file kept its window from opening, or left the list empty; it now says so and can start a new one.
  - Settings from a newer version load. A choice this version doesn't have, such as a newer codec, falls back alone, and the newer version still finds it.
  - Unsaved settings say so. With a full disk, say, a change showed as made but wasn't, and only Appearance gave the reason; now it's undone and the reason shows wherever you are.
  - Settings says why something didn't work. Repair, Delete all downloaded videos, Delete fetched video and Open folder gave the reason only in Transcription.
  - Resuming a finished stretch stops there. A transcription of part of a video, paused just as it finished, went on to the end of the video when resumed.
  - Captions show a stretch just transcribed. Captions read just before a stretch finished no longer replace the newer ones.
  - Open edits show new transcripts. An edit open while one of its videos was transcribed kept its old captions and transcript.
  - Open edits show new waveforms. A YouTube, Twitch or Kick VOD transcribed while an edit of it was open stayed without its waveform there.
  - An edit's chat stays put. Renaming the edit, or undoing a chapter or highlight in it, took the chat off its transcript for a moment and closed the rows opened.
  - VODscriptions replace a failed transcription. One was refused as if the VOD were still being transcribed, and so was one for a paused VOD, which now says to cancel first.
  - VODscriptions without lines keep your transcript. One with no lines to read deleted the transcript made on your computer, and the VOD showed as transcribed.
  - Files missing a format say so. A VODscription file with no format or version is refused saying it has none, not "undefined" or "null".
  - A dropped video is never overwritten. After a crash just as it was added, the next start could put another received video in its place when their names matched.
  - Moved libraries keep videos just received. A video dropped from another app was lost to its VOD if the library's folder was moved before the video was in its place.
  - Clips titled with numbers stay apart. Upgrading from 0.7.1 could give a clip's file to an edit titled with that clip's number, or replace it with another clip's.
  - Upgrading keeps videos it can't reach. A video 0.7.1 kept in a folder that couldn't be read at the first start, as on a disk that's away, was forgotten for good.
  - Videos dropped from apps aren't lost. One that couldn't be added, with the library's disk full, say, was deleted and called unreadable; it's now kept and added at the next start.
  - Starting no longer waits for drives. With videos added from a network or external drive that was away, the window could take long to open.
  - Canceling a received file always works. Cancel pressed just as a video from another app had come was ignored, and the video opened anyway.
  - Drops with no video say so. A file dragged from an archive manager on Linux that isn't video or audio was ignored without a word.
  - Large drops come in whole. Of several hundred videos dropped at once from a zip or another app, those past the system's limit on open files failed.
  - Drops tell of a full disk. A video from another app that didn't fit was blamed on that app, or only said not to be saved.
  - Files from Windows apps come whole. A video dropped from an app that hands it over read to its end came empty and was called unreadable.
  - Files cut short aren't added. A video whose app on Windows stopped partway was added as if it were all there; VODscribe now says it didn't come.
  - Links in a library overwrite nothing. In a library folder brought from elsewhere, a link where VODscribe writes a file of its own is replaced, and the file it led to stays as it was.
  - A linked folder's files stay put. VODscribe no longer takes or deletes your files at start when a folder in its library is a link to one of yours.
  - A full disk keeps library pictures. A changed video's old picture stays until its new one is saved.
  - Your own files stay put. A file of yours in VODscribe's folders, such as a video in its videos folder with a VOD's number in its name, could be deleted at start or with that VOD, or taken for its video.
  - A linked models folder is left alone. VODscribe deleted the other models in it at start, when its models folder was a link to one other apps share.
  - Uninstalling deletes nothing through links. With the box for VODscribe's data ticked, the Windows uninstaller also deleted files in other folders that VODscribe's had links to.
  - Handing out clips follows no links. A clip dragged out or shown in its folder could be written outside the library, through a link in it.
  - Remove says its clips are deleted. It said their files stayed in your Videos folder.
  - Edits keep downloading removed VODs' footage. Removing a VOD stopped it, even what an edit still used, until the edit was opened again.
  - Failed footage isn't fetched without end. An edit kept asking for a video its site refused, or one on a drive that's away, for as long as it was open. It now asks again when it's opened again.
  - Undo no longer loses kept stretches. An edit undone after its VOD was removed with its video plays what was kept, not nothing.
  - Edits keep the chapters of removed VODs. Removing a VOD with its video took the chapters, highlights and cuts out of the edits that used it.
  - Rendered edits stay rendered. One whose VOD was removed with its video showed as changed since, though it plays the same.
  - Renders missing a video say so. An edit rendered while a video file was missing, black there, still showed as rendered once the file was back.
  - Removing keeps a stretch two edits share. Remove and delete the video failed, removing nothing, when two edits used the same moments of a VOD.
  - Removed VODs' chat isn't downloaded. An edit that uses the VOD still gets its chat.
  - Removed VODs' videos aren't downloaded either. One asked for just as its VOD was removed came down all the same.
  - Removing during transcription deletes the video. A VOD an edit used, removed with its video while being transcribed, kept its video and files.
  - Kept stretches keep spaces between words. An edit's transcript ran them together after its VOD was removed with its video, and transcribed stretches kept since 0.5.0 are put right.
  - Removing deletes a dropped video's copy. A video received from another app and removed with its file could stay on this computer until the next start.
  - Play and transcription share one download. On sites without their own player, the video comes down once.
  - Changing quality starts a download over. A video partway in when its Storage quality changed, and carried on after, could come out broken.
  - Opening mid-download no longer stalls playback. A video opened just as the last of it came in could wait where it had got to, though the rest was there.
  - Long downloads spare the disk. What was in of a video was read again from its start twice a second, gigabytes each time for a long VOD.
  - Kept videos play without new gaps. A video whose download ended just as an edit fetched a piece of it could turn black past that piece until it was opened again.
  - Play after Delete video downloads again. A video deleted and played just as its download ended never came back.
  - Deleting videos spares a new transcription. A VOD transcribed again just as its video was deleted could lose what it was downloading.
  - A video asked for again downloads. Play or Keep video, pressed just as the VOD's download was being stopped, did nothing.
  - Stopped video downloads show as stopped. One stopped, or that failed, as soon as it was asked for could go on showing as downloading.
  - Added back VODs stay in the list. One added back just as its removal ended could vanish from it till the next start.
  - Added back VODs play in edits again. A VOD removed with its video while an edit used it stayed a gap there, without its chat, after it was added back.
  - VODs no longer show another's picture. A VOD whose video isn't here could play and render another's, where a clip in its clip bar was changed to begin with that one.
  - The transcript keeps its place. Going back to it from Chapters & highlights with the arrow keys could scroll it up a few lines.
  - Tab goes to lines in view. From the last button above the transcript, it went to a line far above and scrolled there.
  - Stopping a transcription no longer freezes VODscribe. It could freeze while another VOD was being removed.
  - Source builds say where updates are. Check for updates said a copy built from source didn't come from a package, even where one had installed it.
  - Settings says when updates are checked. VODscribe looks at every start as well as once a day, which Settings and the privacy page left out.
  - Cut clips always reach their paste. Pasted while other clips were being made, one could be lost for good if its site no longer had the VOD.
  - Busy disks freeze VODscribe less often. Every change waited for the disk to finish writing, which could stop the window for seconds; now few do.
  - License notices cover the transcription worker. The libraries inside it were left out, and a few of the window's own code.

## 0.7.3 — 2026-11-08

Cut clips now wait for a paste, formats your ffmpeg can't make are grayed out, and a link dragged from a browser adds a VOD on Windows and macOS too. Clips hold up better: a file another app is using stays put, Undo changes the right clip, and starting over keeps your videos. If your library is on exFAT or a network drive, don't go back to 0.7.2, which can overwrite a clip file another app is using.

- Cut clips wait for a paste. Ctrl+X (⌘X) keeps the clip and its file until you paste it, copy or cut again, or quit, so Ctrl+V brings it back at once.
- Formats ffmpeg lacks are grayed out. Settings › Encoding says why when you point at one, and a clip or edit in one says to pick another.
- The search filter shows how to search. Its panel names what the search box takes and links to the full list.
- Refresh details is quicker. On Twitch and YouTube it takes under a second instead of several, and Check for a VODscription shows in the row that it is asking.
- A message when Twitch won't start. If Twitch's player doesn't start when you press Play, a message asks you to press Play in Twitch's own player.
- Drop links from your browser. A VOD link dragged onto VODscribe from a browser or another app adds it on Windows and macOS too, as it already did on Linux.
- Fixes:
  - Twitch starts on the first Play. At some window heights on Windows, its player took the controls under it for something covering it and waited for a second click.
  - Settings shows over an edit's picture. After a clip of the edit's clip bar was opened, the edit's picture drew over Settings and menus until you left the edit.
  - Undo no longer changes another clip. A clip made right after the newest one was deleted could, on Undo, take back a change made to the deleted clip.
  - Undo past a delete keeps one clip. Undoing a change made before a clip was deleted no longer adds a second clip beside the one brought back.
  - A file another app took stays. On a disk without hard links, such as exFAT, deleting or remaking a clip you had dragged into an editor deleted or replaced the file that editor was using.
  - Deleted clips leave no copies behind. A clip dragged to Finder or Explorer, then made again and deleted, left a full-size file in the library.
  - Late changes reach the clip's file. A piece added in the editor just as a clip was made, or while a pasted clip's file was copied, was left out of its file.
  - Clipping again uses the new encoding. C on a stretch whose clip was made before a change in Settings › Encoding makes it again, instead of giving back the old file.
  - Removing a VOD works without H.264. The stretch an edit uses is now kept in your chosen format.
  - A dragged piece reuses its clip. A piece of an edit dragged out of the window was made again, even when its VOD's clip bar had a clip of just that stretch.
  - A dragged stretch is the VOD's footage. Dragging a stretch gave the clip there you had changed in the editor, not just that stretch.
  - A resized clip leaves the jobs list. A clip resized while it waited its turn was still listed as waiting once it was made.
  - New clips wait their turn. After several waiting clips were deleted at once, the next new clip could jump ahead of others.
  - A Mac drop keeps every file. A video dragged in together with one its app hands over only once dropped is no longer left out.
  - Starting over keeps your videos. Start a new library, offered when the library can't be opened, no longer deletes the old one's videos and clips, which are kept with it in library-broken folders.

## 0.7.2 — 2026-11-07

Transcribing now starts from the captions button, and a name in a VODscription opens a card with who they are and their links. Clips come in H.265 and ProRes as well, and videos dropped from zips and other apps are copied into the library. On a fresh Linux system, Twitch and YouTube now play.

- Transcribe from the captions button. Right-click CC under the player, or press and hold it, for Transcribe VOD, the selection, or how much from the playhead; T still transcribes, and the bar's own Transcribe button is gone.
- Names open a streamer card. A click on someone's name or picture in a VODscription's transcript, a highlight or over the player shows who they are and their links in one place. The channel over the player links to its page on every site.
- The timeline shows what's downloaded. A Dailymotion VOD playing as its video downloads is darker past what's in, as an edit's footage still to come is.
- Download notes say less. The notes and tooltips of a video downloading are shorter, and the percent shows only for a download that plays once it's all in.
- Searches leaving words out are quicker. A minus over a wide window, such as -the within:1h, takes a fraction of a second on a long transcript instead of several.
- Drop in videos from zips and apps. A video dragged from a zip in File Explorer or an archive manager on Linux, or one a Mac app hands over only once it's dropped, is copied into VODscribe, listed with the jobs as it comes, and opens once it's in.
- Clips come in more formats. Settings › Encoding adds H.265 and ProRes beside H.264 and DNxHR, and a Proxy, Standard or High quality, for clips and edits alike.
- Dropping on DaVinci Resolve offers MOV. On Linux, where Resolve can't open MP4, a clip or edit dropped on it is held back and VODscribe offers to switch to MOV, in place of the library's note.
- Clips now live in the library. A clip or edit dragged out or shown in its folder still goes by its title; the ones already in Videos/VODscribe stay there.
- Open on Twitch drags as a link. Drag Open on YouTube, Twitch or Kick, beside the VOD's title, to a browser or a chat to share where you are.
- The jobs list shows three first. Past three, N more at its foot shows the rest.
- Refresh a VOD's details. Refresh details, in a site VOD's menu, gets its channel's link and any VODscription or streamer card published since. Nothing the VOD has is lost.
- VODscription offers remember your answer. With Don't ask again ticked, Use or Not now holds for the VODs you add after, until you change it under When a VODscription is found in Settings › Privacy.
- Notes all say Don't ask again. The note before downloading, the Resolve note and the VODscription offer have the same box, and it matches their Ask switches in Settings.
- Clip settings have their own section. Settings › Encoding has the clip format and quality; Storage keeps the downloaded and fetched videos.
- Bug reports start from a form. The website's support page has Report a bug and Suggest an idea, which open a form on GitHub, and Write to support, which starts an email with the same questions.
- Support answers common problems. The support page says how to search, why Twitch or YouTube may not play on Linux, how DaVinci Resolve on Linux takes clips, and where to ask for accessibility features.
- Releases mark the version you're reading. On a wide window, a bar in the list of versions beside the notes follows the release you've scrolled to.
- Fixes:
  - Twitch and YouTube play on Linux. A fresh Ubuntu or Fedora lacks the decoder their video needs, so it didn't play or stayed black; the package now brings it in.
  - Twitch keeps a mute before Play. A mute set on the bar before Play was lost, and the video played with sound.
  - Held menus shade the hovered item. With the speed button pressed and held, the speed under the pointer wasn't shaded as a hovered one is.
  - YouTube shows captions once. With CC on, YouTube's own captions in its player are turned off, as ours show under it.
  - Every Twitch channel shows its picture. A VOD you add from a channel whose name differs from its login, such as a Korean one, gets the streamer's picture too.
  - A Mac drop keeps your files. A file you saved under the clip's name while the clip was being made is no longer deleted or written over; VODscribe says a file of that name is already there.
  - Progress keeps moving during clip drags. On Linux, transcriptions, downloads and clips no longer freeze while an app waits for a clip you dragged out.
  - A clip has one way back. In the editor, a clip of a VOD showed both Back to the VOD and a link to the same VOD; one pill does it now.
  - Clip links to videos click again. In the editor, when a clip's row of links to its videos scrolls sideways, a click on a link's lower half did nothing on some Linux systems.
  - Undo keeps the clip bar's order. A clip pasted in the middle of the clip bar came back last when redone, and so did one deleted from there when undone.
  - Edit timeline frames load while playing. The small frames on an edit's timeline, of videos not yet seen, waited until you paused.
  - A moved library finds its files. A library copied or moved to another folder or computer lost its kept videos, audio and clips.
  - Re-added VODs leave no old files. A VOD removed and added again before its download stopped kept its old files on disk.
  - Quitting stays quick during an erasure. Right after a VOD with a long chat was removed, VODscribe could take seconds to close.
  - Menus answer their first click. After a Control-click on a Mac, or a press the system called off, the next click on a row's menu could be ignored.
  - Made by opens the site too. A click on the credit under VODscribe's name did nothing, and its words could be selected.

## 0.7.1 — 2026-11-05

The clips and edits being made now show in a list at the foot of the library, where you can follow them, cancel one or move it up the line. Copy, cut and paste work on clips, and on Linux, Windows and a Mac a clip dragged out of the window goes at once. The service that brings a VOD its annotations is called VODscription from now on.

- Copy and paste clips. Ctrl+C (⌘C) copies the selection or the clips picked, and Ctrl+V (⌘V) pastes them on a clip bar or into an edit, after what's selected, or at the playhead when nothing is.
- Cut clips with Ctrl+X. Ctrl+X (⌘X) copies the clips picked and takes them off their bar, or out of the edit.
- Copied clips go on the clipboard too. Each is a line of text, with a link to the moment for a site's VOD.
- Ctrl+A can select the whole timeline. Ctrl+A (⌘A) over the player, the timeline or the transcript selects the whole timeline, ready to copy; over the clip bar it still selects all the clips, and over the library its list.
- On Linux, clips drag out at once. The drag doesn't wait at the window's edge for the file, which lands where you drop it once it's made; a file manager waits for it (Dolphin takes each file as it's ready, in a KDE session or not), and Escape before then lands nothing.
- On Windows, clips drag out at once. File Explorer copies the clip in once it's made, showing its copy dialog meanwhile.
- On a Mac, clips drag out at once. Finder shows the file with a progress bar until it's made, and its cancel button stops it.
- Clips start as you pick them up. From a video on this computer, a stretch's clip, or several, is made from the moment you pick it up, first in line; a site's is downloaded once the drag leaves the window, and a clip of an edit follows its videos.
- Long downloads no longer ask first. A clip downloaded from a site is made however long it is.
- Some apps take finished files only. If one takes nothing or refuses the drop before the clip is made, VODscribe says which app it was, and the clip shows on the clip bar to drag again once it's ready.
- A clip still being made drags out. Drag it from the clip bar as you would a ready one.
- Dropped clips show in the jobs list. A clip made only for a drag stays off the clip bar; once you let it go on another app, VODscribe says it's being made, and it's in the list at the bottom of the library, where Cancel stops it and nothing lands.
- A drag called off makes nothing. Escape, or a drop on nothing, stops the clip's making; dropped on the clip bar, it's kept there. If the clip can't be made, VODscribe says why only when you let it go on another app.
- A carried stretch shows a dashed outline. Alt-dragging (Option-dragging on a Mac) a stretch of the timeline outlines what you picked up as soon as the drag starts.
- An unpicked stretch is carried alone. Alt-drag a stretch from outside what's picked and the others are let go, as in a file manager.
- Dragging an edge draws a guide line. On an edit's timeline (or a clip's, in the editor), a dashed line runs down the waveform where the edge is, to line it up with what you hear and see.
- The annotation service is called VODscription. The service that brings a VOD's published transcript, chapters, highlights and cast has that name throughout the app and the website: the gift button offers the VOD's VODscription, and a library row's menu has Check for a VODscription and Check all VODs for VODscriptions.
- Streamer pictures show by channels. For a VOD with a VODscription, the picture shows beside the channel's name under the VOD's title and in its row in the library.
- A list shows what's being made. At the bottom of the library a line says what's under way, as a file manager shows its copies: the clips and edits being made, how far the current one is, and the VODs being erased after you removed them. Click it for the list, with each one's name, what it's doing, how far it is, and a button to cancel it.
- Waiting clips and edits can be reordered. Drag a clip or edit that's waiting up or down the list to have it made sooner or later.
- A canceled clip or edit says so. A canceled clip says so on the clip bar (clip that stretch again to make it); a canceled edit is left not rendered.
- Removed VODs are erased at once. It's erased beside whatever is being made rather than as VODscribe quits, so quitting is as quick as with no VOD removed. Quit, or cancel it in the list, before it's done, and the rest is erased when VODscribe next starts.
- The donation links are gone. They're off the library and the screen shown when no video is open.
- The two privacy settings are renamed. Settings › Privacy has "Enable VODscription annotations for VODs" and "Enable streamer pictures from img.vodscribe.com", which work as before.
- Help opens a support page. It lists email, the issue tracker and how to report a security problem.
- Settings decide which notes are shown. A note you hid can be turned back on, such as Ask before downloading from a site in Privacy.
- Short windows show the player alone. Show transcript and chat, at the right of the player's controls, swaps them, and the transcript stays in its place as you open other VODs.
- Hide the video from the controls. It's at their far right, and the button at the right of the VOD's title brings the video back.
- Set the volume before Play. On a YouTube, Twitch or Kick VOD it works before their player loads, which then starts at it.
- Right-click opens speed and Transcribe menus. Holding the button still works too.
- F11 toggles full screen too. On Linux and Windows it works as F does.
- Fixes:
  - Full screen works the second time. On Linux with GNOME, the video could stay over the whole screen, cropped and without its controls, until you switched windows.
  - Sites' players keep the volume. YouTube, Twitch and Kick start at the volume last set, and one set there is kept for every player.
  - Player buttons fit narrow windows. With the library beside a narrow player, full screen and the sound controls went past the window's edge.
  - Timeline clicks stick on a Mac. In a sound file not yet played, the playhead could go back to the start a moment after the click.
  - An edge can't empty the selection. Moving a selection's edge with , and . onto the other edge stops a frame short, where it left a selection of nothing that Delete and C refused.
  - B twice quickly makes one cut. It made two on the same frame.
  - Splitting at a join leaves no sliver. In an edit, Split (B) on a selection that ends where two pieces meet left a sliver of the earlier piece cut off before the join.
  - Clips can start with another clip. A clip bar failed to show when one of its clips started with a clip, edit or highlight dropped into it, such an edit couldn't be put on a clip bar, and VODscribe could fail to start if it quit while that clip was being made.
  - Undo brings a clip back whole. Editor changes to a clip on a VOD's clip bar, a line struck or a clip dropped in, survive Delete then Undo, and a paste's Undo then Redo.
  - Undoing a resize makes the clip again. On an edit's clip bar, Undo or Redo of a clip's new length left its video as it was.
  - The download note survives a drag. A site's clip pulled out of the window before you've answered the note asks there and starts no drag; Download clip puts it on the clip bar to drag out once it's made.
  - The transcript keeps its scroll position. Switching the transcript's heading to Highlights (or Chapters) and back started the transcript again at the top.
  - The Transcribe menu lists each stretch once. Near a VOD's end, lengths that would run past the end are left out, as To the end covers them.
  - Cuts before playing use the right frames. Lines picked in the transcript of a video that hasn't started playing are cut on its frame grid, not on that of the video open before it.
  - The Marks toggles show your saved choice. Just after a VOD opened, the Timeline panel could show both kinds of marks on for a moment, and a click then was lost.
  - Arrows work after clicking anywhere on a row. A click anywhere on a row, not only on its title, lets ↑ and ↓ move to the row before or after.
  - Clicking a row closes its menu. A row's right-click menu stayed open when you clicked the row; now a click anywhere outside it closes it and does nothing else.
  - Show in folder works during a download. While a VOD's download is in progress, paused or stopped by an error, it shows the partial file as it is.
  - A VOD reopens where it was left. A step or jump made just before opening something else could be forgotten, and the VOD came back a step earlier.
  - Reload brings back what was open. Reload, in the right-click menu, reopens what was open where it was, instead of leaving nothing open while the video's player carried on.
  - Undo undoes the latest change. Undo (Ctrl+Z) pressed right after a change, such as moving a mark, could undo the one before it instead.
  - Clicking elsewhere clears picks. A plain click on the timeline, or on empty space in the clip bar or the library, lets go of the stretches, clips and rows picked; a stretch selected with I and O stays.
  - Search lets go of the keys. A click on the player, the timeline, the transcript, the clip bar or the library, or Escape, takes the cursor out of a text field, so Ctrl+C, Ctrl+V and the player's keys work at once.
  - A dragged edge stays selected. After you drag the edge of a piece on an edit's timeline, or of a clip in the editor, , and . move that edge a frame at a time.

## 0.7.0 — 2026-10-30

A VOD can now come with annotations: a transcript that reads like a chat, with who's speaking, and chapters and highlights in a column of their own, offered when you add the VOD. Picking and dragging clips, rows and stretches works as in a file manager, a video on this computer shows its picture the moment it opens, and the choices VODscribe remembers, such as the volume, now last after it restarts.

- Videos on this computer open on a frame. A file or a kept video shows its first frame, or the one where you left it, instead of its library picture, and Play starts at once, without a moment of black while the video gets going.
- The keyboard button moved right. It sits at the right of the player's controls, beside the captions and full screen buttons, just above the cheat sheet it opens.
- Downloaded VODs have a shorter note. A VOD from a site whose player VODscribe can't show says just "Press Play to download the video and watch it here." under its thumbnail; the note before downloading still explains why.
- A missing waveform is a thin line. Where the timeline has no waveform (a VOD not transcribed there yet, a stretch of an edit without one), a thin line replaces the thick bar, so the waveform stands out from what isn't there yet.
- Clicking a clip selects it. As in a file manager, clicking another selects that one instead, and clicking the selected one again lets it go; Ctrl-click (⌘-click on a Mac) and Shift-click still pick several.
- Each clip has a play button. It plays the VOD from the clip's start.
- Double-clicking a clip opens the editor. The editor's top names the VOD or edit the clip comes from before the clip's own name. Click that name, or Back to under the player, to go back to that clip bar with the clip selected.
- Long clip bars scroll sideways. The mouse wheel over a long clip bar scrolls it sideways, and so does dragging with the middle button held down.
- Clips are added and saved by dragging. A clip's Add to an edit (+) and Save a copy buttons are gone: drag the clip onto an edit in the library to add it there, with any cuts you made in it in the editor, as + put it, or out of the window into a folder or a video editor to save a copy.
- The clip bar's several-picked row is gone. The row at the start of the clip bar (how many, with Clip, Add to edit… and Remove) gave way to the same keys and gestures as for one: C, or Clip under the player, clips each stretch picked, Delete takes the picked clips out, and dragging any of them carries them all, in the order you picked them. Escape, or a click on empty space, still lets them go.
- Edits have selections as VODs do. Lines chosen in its transcript, or a stretch set with I and O, show both edges on the timeline, to drag or, once clicked, move a frame at a time with , and . (or as far as the arrows, J and L go). Split (B) cuts both ends, Escape lets it go, and Delete takes it out of the edit as before.
- Holding an edit's picture picks up a stretch. As on a VOD's player, holding the picture picks up the stretch at the playhead, or its piece, to carry onto an edit, the clip bar or out of the window.
- Edits have a Clip button. As C does, it clips the stretch at the playhead, or what's selected, to the edit's clip bar, and it can be dragged the same way as a VOD's.
- A adds picked clips to an edit. With clips picked in the clip bar, or stretches picked on the timeline, A picks the edit they go in, and where in it, without dragging them, as A does on a highlight.
- Clips can be any length. The three-hour limit is gone.
- An edit's source links moved. An edit's source links sit on the clip bar's row, as a VOD's edit links do, so the player gets the row back.
- The transcript follows from the start. From the moment a VOD or an edit opens, the line at the playhead is lit and in view.
- The transcript follows every playhead move. A click on the timeline, a highlight or chapter, a search result, the arrow keys and J and L, or a seek in the site's own player all move it, and a jump far away puts the line a third of the way down. Scrolling the transcript yourself still stops it following, and Follow along brings it back.
- Annotated transcripts read like a chat. A person's lines sit one after another under one heading with their initial in a coloured circle, their name in their colour and when they started; a new heading comes when someone else speaks, a new chapter starts or after a pause of more than 20 seconds.
- Unnamed lines sit under Unknown. In a transcript that names others, lines nobody is named for get a heading of their own with a plain outline of a person in its circle, so they never read as said by the person before them.
- Each chapter opens with a divider. The divider in the transcript shows the chapter's emoji and title.
- The speaker and chapter stay in view. As you scroll a long transcript, the chapter and the heading of the person speaking (Unknown over unnamed lines) stay pinned until the next heading pushes them up, a new chapter pushing up both, and a line a search, the timeline, the arrow keys or Follow along take you to shows below them. Click the name to open their channel, or anywhere else on it to go back to where their lines or the chapter start.
- Characters link to their streamer. When annotations name the streamer behind a character, the name in the transcript links to their channel and their picture replaces the initial, which stays when there's no picture; the heading reads the character's name with the streamer in parentheses, "Mr. C (Burn)", and so does Cast above the transcript, with a link to their channel.
- Cast and highlights show pictures. The same picture, or the initial in their colour, is beside each name in Cast and beside each person in an opened highlight.
- Opened highlights use short names. It's the short name the annotations give, the character's own, never cut off but wrapped in a narrow column, and a person whose streamer is named links to that streamer's channel (point at it to see who and where).
- Highlight rows show who's in them. Small overlapping circles at the end of the row's time and length leave the title the row's whole width.
- Names link to a stream's same moment. When annotations say another streamer was live at the same time, their name opens their stream at that moment instead of their channel: a transcript heading at when its lines start, a person in an opened highlight at the highlight's start, and Cast at the playhead. Outside their stream, or when VODscribe doesn't know when this VOD started, the link is their channel as before.
- A stream in your library opens there. Otherwise it opens on Twitch or YouTube at that moment, and a Kick video at its start, as Kick's links can't name a time; point at the name to see where it goes, and one that opens in your browser shows the small outward arrow after it, as other links that leave the app do.
- Text-to-speech voices read as TTS. A text-to-speech voice in the cast has a voice sign in its circle and links nowhere.
- A VOD can come with annotations. They bring its transcript, chapters, highlights, who's speaking, what the stream is doing, and its chat.
- Chapters show above the timeline. They're gray slices, each with its emoji when the file gives one (🎮 for a game, 💬 for a chat), the one playing is named beside the VOD's title, and a thin band under them shows when it's a game, just chatting or an event.
- Highlights show on the timeline. Each is its kind's emoji (😂 funny, 🔥 hype, 🍿 drama, 💛 wholesome and more; ⭐ for a kind the app doesn't know), several close together show as one with how many, pointing at one shows its title and why it stands out, and a click goes to it.
- Cast lists who's speaking. Transcript lines name their speaker in that person's colour, and Cast above the transcript lists everyone with their role and other names.
- Newer annotations keep your own changes. They replace what the last ones brought, but your own marks stay, and so does an imported chapter or highlight you renamed or moved, without the newer annotations adding their copy beside yours.
- Chapters and highlights get a column. It runs the full height of the window on the right, as the library does on the left, with the player and transcript between, in the app as on the website; it scrolls on its own and keeps the chapter and highlight playing lit and in view.
- The column and timeline light together. Point at a chapter or highlight in the column and it lights up on the timeline, and point at one on the timeline and its row lights up.
- Narrow windows switch transcript and highlights. Three columns need a window about 1440 px wide or wider with the library showing, 1000 px without it; narrower, or on a phone on the website, a Transcript | Highlights switch on the transcript's heading shows one or the other in the same place. It reads Chapters, or Chapters & highlights, when that's what the VOD has, and the one you leave open stays open.
- The column shows only with chapters or highlights. It shows for a VOD or an edit with chapters or highlights; otherwise the transcript has the room, and on a narrower window the switch's Highlights side is greyed.
- The side columns can be hidden. Click the edge between the library and the player, or between the player and the column, to hide that side, and click it again at the window's edge to bring it back; point at an edge and an arrow by the player shows which way it goes. Ctrl+Shift+B and Ctrl+Alt+B (⇧⌘B and ⌥⌘B on a Mac) do the same, the side stays hidden after VODscribe restarts, and with the library hidden the column fits beside the player on a narrower window.
- Highlights drag into edits. Drag a highlight onto an edit in the library, or onto Make new edit, and it goes in as one piece named for it. From the keyboard, press A on a highlight (or right-click it, or use the menu key) to pick the edit to add it to.
- Your and imported marks can be hidden. The Timeline button above the transcript has two toggles, Your marks and Imported marks, for the chapters and highlights you made and those from annotations, on the timeline, in the transcript and in the column; both start on and stay as you leave them.
- The column's heading has Copy chapters. As a chapter's title box does, it copies every chapter with its time, ready for a YouTube video's description.
- Adding a VOD offers its annotations. For a Twitch, YouTube or Kick VOD with annotations published, VODscribe offers "A transcript and annotations are available for this VOD", with Use, Not now and Don't ask again. Use brings in its transcript, chapters, highlights and who's speaking in place of an earlier import, keeping the chapters and highlights you made, and the dialog says when a transcript made on this computer will be replaced.
- A gift button marks annotated VODs. At the left of the row, it asks the file host again and offers them, or says you have the latest already, with Replace anyway; with asking turned off in Settings › Privacy, it goes by what the file host said last time and says so.
- Check for annotations asks again. Right-click a VOD from a site in the library and pick it; for a VOD from another site, it says annotations are only published for Twitch, YouTube and Kick VODs.
- Your library is checked for annotations privately. At every start VODscribe downloads one small list of every VOD with annotations, again only when it has changed, and checks your library against it on your computer, so the file host never learns which VODs you have and is asked about one only when the list has it. With asking turned off in Settings › Privacy, nothing is downloaded or asked.
- A dot marks newer annotations. A VOD found shows its gift button, with a dot on it when its annotations are newer than yours, and the dialog says a newer transcript and annotations are available.
- Check all VODs for annotations checks everything. Right-click any VOD from a site in the library and pick it when you hear annotations just went up.
- Picking works as in a file manager. In the library a click opens a row and picks it alone; Ctrl-click (⌘-click on a Mac) then adds another or takes one out, Shift-click picks the run from the last one clicked, and Ctrl+Shift-click adds that run, in the library, the clip bar and on the timeline alike.
- Arrow keys move through the library. Press ↑ or ↓ to open the row before or after, or with Shift held to pick the run to it; Escape, or a click below the list, lets go of all but the open row.
- Alt-click picks a timeline stretch. Alt-click (Option-click on a Mac) picks the stretch between cuts there by itself, Ctrl+Alt-click (⌘⌥-click) adds it to the others, and Alt-drag still carries it out.
- Dragging several shows a pile. The first thing's picture shows over its waveform, as dragging one clip always has, with up to two more stacked behind it and blank cards past three, up to ten, and a count such as 3 stretches; one thing picked by itself drags as if it weren't picked.
- Every library row has a menu. Right-click it (or use the menu key): a VOD's has Show in folder for a file on this computer, Open on Twitch (YouTube, Kick) and Copy link for a VOD from a site, with Show in folder too once its video is downloaded, then Add to edit…, Check for annotations (for a VOD from a site) and Remove…; an edit's has Show in folder once it's rendered, Add to edit… and Delete edit…. In a menu ↑ and ↓ move, Enter picks, and Escape closes it.
- Rows get a Show in folder button. A file's row, and that of a VOD whose video is downloaded, has a Show in folder button, as a rendered edit's row has.
- Removing one VOD asks first. As removing several does, it says its transcript and any downloaded audio or video are erased from this computer.
- VODs opened before open at once. Everything is in place as it opens, and the same goes for the VOD your pointer rests on in the library and the ones beside the open one, which are read ahead.
- Asking for annotations can be off. Settings › Privacy has "Ask the file host whether annotations exist for your VODs", on to begin with; asking sends only the VOD's site and its id on that site, and turned off, or with Don't ask again, nothing is asked.
- Streamers' pictures can be turned off. Under it, "Load streamers' pictures from img.vodscribe.com", also on to begin with, brings the pictures of the streamers annotations name from there, which gets the streamer's site and login and your IP address and passes you on to Twitch's or Kick's own picture; turned off, nothing is asked and their initials show instead.
- Ctrl+Q quits VODscribe. Ctrl+Q (⌘Q on a Mac) quits, as closing its window does.
- Fixes:
  - Playback survives the download finishing. A VOD from a site whose player VODscribe can't show, played while its video downloads, lost its picture when the download finished and refused to play on; it carries on from the video kept, where it was.
  - Opening a VOD moves less. The caption strip under a site's player stays put instead of vanishing for a moment and pushing the timeline and the transcript down, the transcript doesn't call the whole VOD "not transcribed" for an instant before its lines appear, and much less moves as the chat and the chapters and highlights arrive (the chat's minimap still shifts a little).
  - Opening videos back to back works. A video on this computer sometimes stopped at "The player was closed while opening." with no picture, its open cancelled by the close of the one before it.
  - The title's time follows the playhead. It shows and copies a link to where the playhead is, in the app and on the website, and Open on Twitch (or YouTube) beside it opens that moment too; both stayed on the moment you last jumped to, and a VOD played from its start never showed the time at all.
  - Twitch selections start where you clicked. Pressed right after a click on the timeline, I (or O) started the selection at 0:00 if Twitch's player was still loading there, so the whole VOD was selected.
  - Kick links copy without a time. The time beside a Kick VOD's title copies its link without the time Kick ignored, as Kick's links can't say one, and pointing at it says so.
  - The timeline's thumbnail sits left of the pointer. It shows just to the pointer's left (to its right only at the timeline's left end), the time still centred on the pointer; on the right, where what you drag also appears, it could look like a hover that didn't go away.
  - The time follows arrow keys at once. On a video on this computer, → or ← (or Shift with them) moves the time shown at once, as a click on the timeline does, where it waited for the new frame to be drawn.
  - Another video shows its own time. Opening a file, a kept video or an edit while another plays showed the previous one's time under the player for a moment, until the new one's first frame.
  - Untranscribed edits show the CC button. An edit whose videos aren't transcribed shows it, off, as a VOD does, so the player's buttons don't move once its captions come.
  - Errors show at the window's bottom. What goes wrong with a chapter, a highlight, a cut, an edit or a clip shows there wherever you are, and stays until you close it or it's put right. In an edit, a chapter or highlight that couldn't be added, moved or renamed said nothing, Show in folder on an edit's row said nothing with a VOD open, and a clip that couldn't be made said so only in the clip bar, which isn't there while the player is hidden.
  - C twice in an edit makes one clip. Each press on the same stretch made another clip, where on a VOD it makes one; pressed again on a clip that failed, C tries it again.
  - Clipping a selection twice makes one clip. A second press of C or click on Clip, before the first had cut the selection's ends, also clipped the stretch the playhead was in, between the cuts there were before.
  - Clips finish when their VOD is removed. A clip on an edit's clip bar stopped when the VOD it's cut from was removed from the library meanwhile, and showed as being made until VODscribe restarted.
  - Deleting an edit deletes its clips' files. The clips on its clip bar go with their files (unless you dragged one out of VODscribe), as with a VOD's clips; their files stayed in the clips folder.
  - A deleted clip closes in the editor. Deleted from its clip bar, or with the edit or VOD whose clip bar it's on, it stayed open though it was gone.
  - Changing a clip's chapters remakes its file. A clip changed in the editor, so that its file has its chapters, is made again when you add, rename or move a chapter in it, as on undo; its file kept the chapters it had before.
  - Alt-dragging inside a piece carries that stretch. Alt-dragging (Option-dragging on a Mac) the stretch between two cuts inside one of an edit's pieces, such as a clip put in it, carried the whole piece.
  - Choosing lines lets go of marks. In an edit, lines chosen in the transcript while a chapter or highlight was selected left it selected, so Delete took the chapter or highlight instead of the lines.
  - Undo in the message offers Redo. After removing pieces, lines, clips or stretches, Undo in the message offers Redo once used, as Ctrl+Z (⌘Z) does, and says when there's nothing left to undo; it offered nothing.
  - Letting go outside ends a drag. A clip, a library row, the Clip button or a transcript line pressed and let go outside the window started carrying, or selecting, when the pointer came back over the window with no button held.
  - A long drag back isn't a click. Let go where it began after more than half a second, it also opened the row or played from it.
  - Transcription stops when VODscribe crashes. When VODscribe crashed or was ended from outside (a task manager, a log-out), the transcription ran on for a while in the background; something started in the instant you quit, such as a download or an export, stops too.
  - Filter text set by search is clearer. When the search text sets the filter, such as with in:chat or within:30s, the descriptions under Audio and Chat and the units beside Within were faded twice over and hard to make out, in the dark theme most of all.
  - Chatters' names are always readable. In search results and chat they keep their own colour, but a dark one, such as Twitch's default blue, is lighter on the dark theme, and a pale one darker on the light theme.
  - Kept stretches keep subs, gifts and tips. Deleting a VOD with its video while keeping the stretches its clips use turned the subs, gifts and tips in their chat into plain messages; stretches kept that way while the VOD is still in your library get them back.
  - Copied chapters keep one per line. A chapter title with a line break in it, as one from annotations can have, added lines YouTube read as chapters of their own.
  - Click then Ctrl-click picks both. In the library, a click on a row and then a Ctrl-click (⌘-click on a Mac) on another picked only the second, and a click on a row left what was picked before it as it was.
  - Ctrl+A doesn't select the page's text. Over places such as the library page's main side, Ctrl+A (⌘A) selected all the text on the page.
  - Remembered choices last after a restart. The volume, the speed, captions on or off, whether chat shows and the other choices VODscribe remembers were forgotten at every restart of the app as installed, since 0.1.1.
  - Quitting with a video open is quick. With a video on this computer open, it took two seconds, the window left on screen meanwhile.
  - On Linux, the window closes at once. The window stayed up for up to three seconds while VODscribe erased the VODs you'd removed from the library.

## 0.6.0 — 2026-10-24

VODscribe no longer transcribes everything you add: transcribe a VOD, or just the stretch you picked, when you want its transcript. YouTube, Twitch and Kick VODs get captions in a strip under the player, search learns words in any order, minus, OR and from:, and you can pick several clips, stretches or VODs at once and drag them into an edit together.

- Site VODs get captions below the player. YouTube, Twitch and Kick VODs get captions from their transcript in a strip under the player, since nothing may be drawn over a site's player, turned on and off with the same captions button. With captions on, the strip is there as soon as the VOD opens, so the timeline and buttons below don't jump when you press Play.
- Player buttons show before Play. A video on this computer (a file, a kept or downloaded video) shows them under the player as soon as it opens, so set them first and it starts that way.
- The speed you pick is remembered. Like the volume, it holds for every video and after VODscribe restarts.
- Other sites' VODs play by downloading. A VOD from a site whose player VODscribe can't show (anything but YouTube, Twitch and Kick) shows its thumbnail; press Play to download its video, after the usual note about downloading, and it plays in VODscribe as it comes in, waiting where it hasn't yet, then stays on this computer. A site whose video can't come in parts plays it once it's all in, and Keep video on the row does the same.
- The timeline shows a picture of each moment. Pointing at the timeline of a video on this computer (a file, a kept video, an edit's pieces), or dragging the playhead, shows a small, slightly see-through picture of that moment in the waveform beside the line and the time, staying in place as you move.
- Dragging a selection's edge shows that frame. For the end, it's the last frame inside the selection, which the player shows too.
- The pictures are made in the background. They're made from when a video is added, so a long one takes a moment, and between two keyframes (far apart in a screen recording) they show the one before the pointer, the frame the picture there is made from. Once the video has played, rest the pointer and the picture becomes exactly the frame there, the one Play would start on, and Play there starts at once, without the wait while it finds the frame.
- Twitch VODs get volume and mute controls. They sit under the player, kept in step with Twitch's own; Twitch's player has no speed setting, so that one stays out.
- The keyboard button opens a cheat sheet. It opens under the player's controls, so the picture doesn't move down, with the keys in four short columns, Playing, Cutting, Marks and More (two by two in a narrow window, scrolling in a short one), each with a few words on what it does, an edit's own keys under Cutting, and All controls › to open Settings › Controls. Left open, it stays open for every VOD and edit, and after VODscribe restarts.
- Captions gray out until transcribed. It says to transcribe for captions, and a video file's captions come as soon as a part of it is transcribed, without opening it again.
- Site waveforms show only where transcribed. Elsewhere on the timeline of a VOD from a site it's a flat line.
- Pick several things at once. Ctrl-click (⌘-click on a Mac) clips in the clip bar, stretches between cuts on the timeline, or VODs and edits in the library to add each or take it out again, Shift-click to pick the whole run from there to here, or drag a box over them from empty space in the clip bar or below the library's list.
- Picked things are numbered in order. With two or more picked, each shows its number in the order you picked them, and the clip bar or the top of the list says how many, with what you can do with them; a plain click still plays, opens or moves the playhead as before.
- Escape lets go, and Ctrl+A picks everything. Escape, or a click on empty space, lets them go; Ctrl+A (⌘A) picks everything on the side of the window the pointer is on, the library's whole list or, over the player, timeline, transcript or clip bar, all the clips.
- One kind of thing is picked at once. Picking clips or stretches lets go of library rows and the other way round, and selecting a cut, chapter or highlight lets go of both, so Delete always acts on just what's selected.
- Clip and delete several at once. With stretches picked on the timeline, C (or Clip) makes a clip of each in the order you picked them; Delete takes the picked clips out of the clip bar, and in an edit the picked pieces too, in one go that a single undo brings back.
- Drag what you picked into an edit. Drag one of the clips or rows picked, Alt-drag a picked stretch, or pull a picked piece off an edit's timeline, and it all goes in, in the order you picked it, as one step a single undo takes back; a VOD picked in the library goes in whole, as one piece. Let go on an edit in the library to add them at the end of its timeline, on "Make new edit" to start a new one, or with the edit open, on its timeline where the marker shows, or on its clip bar for a clip each.
- Several clips drag out in one go. Picked clips dragged out of the window, into a video editor or a folder, take all their files in one drag, once each is made.
- Add to edit… works without a mouse. Above the clip bar's picked clips, or the library's picked rows, it lists your edits, then puts them on the edit's timeline, at the end, or on its clip bar.
- Adding a VOD doesn't transcribe it. A VOD or video file opens, ready to watch and clip, and its row says "Not transcribed" until you click Transcribe there. One partly transcribed says how much ("Transcribed 24:00 of 3:04:00"), and Transcribe the rest does what's left.
- Transcribe sits under the player. At the right beside the captions button (or T), it transcribes the selection, again if need be, replacing its lines, or else what isn't transcribed yet of the whole VOD, or all of it again, after asking, once it all is; pointing at it lights up on the timeline what it will transcribe, as Clip does.
- Hold Transcribe to start at the playhead. Pick 5 minutes, 15 minutes, an hour, to the end, or the whole VOD, and it remembers your last choice.
- The transcript marks untranscribed parts. Each says from when to when, with Transcribe for just that part, and a part waiting or being transcribed says how far it is, with Stop. A VOD with nothing transcribed yet offers Transcribe the whole VOD or Transcribe from here, and while a part is transcribed, the top of the transcript says which.
- Search finds phrases across lines. A phrase that runs from one line of the transcript into the next is found, and a result over several lines shows them all, each part found marked.
- Quoted words are found in any order. They need only all be said within 20 seconds of each other, as in `"all" "words" "any" "order"`, while unquoted words are still a phrase, in order, and the two mix: `nice "clutch"` finds "nice" with "clutch" anywhere near it.
- A minus leaves out matches. Put it before a word or a quoted phrase to leave out matches with it nearby, as in `i did it -frick`.
- OR finds either side. AND binds more tightly than OR, and brackets group, as in `well that was OR damn` or `(from:alice "hi") OR (from:bob "gg")`.
- Searches show how they were read. Under the search box, a search with more than one part shows as chips, OR between the alternatives, brackets round groups and a crossed-out chip for a minus, and a search VODscribe can't read, such as one with a quote left open, says what to fix there instead.
- Search learns from, in, within, after, before. Type `from:name` for what a channel said and wrote or a chatter wrote (`from:"Some One"` for a name with a space, `from:ada,marlowe` for several; alone it lists everything they said and wrote), `in:chat` or `in:audio`, `within:2m` for how close together the words must be (seconds, minutes or hours; 20 seconds unless you say), and `after:1:20:00` or `before:2h` for where in the VOD. Each one shows as a chip with an × to take it out of the search.
- The search filter gains Within and From whom. From whom suggests names as you type, channels first, then the people in chat, takes several separated by commas, and alone lists everything they said and wrote; for a YouTube channel, it says their name in chat can differ from the channel's. What you type wins over the filter, which then shows the typed value grayed out, set by the search text.
- Empty searches say what wasn't searched. In a VOD transcribed only in part, it says that only chat and the transcribed parts were searched, with Transcribe the rest; across all VODs, it says how many aren't transcribed, so only their chat was searched.
- Delete removes picked library rows. So does Remove… above the list, which asks once, saying how many of each.
- Transcribe works on picked VODs. With several VODs picked in the library, pointing at Transcribe on one lights up all the picked ones it would transcribe, and a click asks for them all, transcribed one after another in the order you picked them.
- A file's library picture comes later. It's a frame an eighth of the way in, not a tenth, from the small frames VODscribe keeps of each video on this computer for the timeline.
- Settings opens as its own window. It has a section list instead of a dropdown, and in its Help section, Reset settings and Repair VODscribe sit apart under Reset and repair, marked in red as the other buttons that delete things are, each with a line on what it does.
- Every keyboard control can be changed. In Settings › Controls, give an action several keys, modifiers allowed, and reset one or all.
- Fixes:
  - A started selection survives a timeline click. A selection started with I (or O) stays when you click the timeline to move the playhead, so O (or I) there ends it where you clicked; Escape still lets it go.
  - Seeking in .ts files shows the right frame. In an MPEG-TS video file, moving the playhead or stepping a frame showed one from up to a few seconds later, the next keyframe, and stepping there stood still on it.
  - On a Mac, folder permission waits are explained. The first time you play a file from your Downloads, Desktop or Documents folder, it says so while macOS asks, rather than sitting black.
  - Media controls show Twitch titles again. The desktop's media controls show a Twitch VOD's own title and artwork again, as before 0.5.0; turning WebKit's Media Session off then, for a desktop freeze seen once on GNOME, didn't reduce what WebKit tells the desktop and left the controls a bare title.
  - Early seeks in an edit hold. Moving the playhead in an edit or a clip just opened in the editor, before it was ready to play, put it back a moment later, so a cut (B) missed where the time showed and Delete after it took the whole piece, not the stretch at the playhead.
  - A scrolling clip bar takes clicks again. On some Linux systems, with more clips than fit, a click on the lower half of a clip, its name or its buttons did nothing.
  - Edit timelines show site VOD pictures. Pointing at an edit's timeline shows the small picture over pieces of a VOD from a site once that part of its video is downloaded, not only over pieces of video files.
  - Stopping a transcription keeps its lines. The lines transcribed so far were thrown away.
  - A chat that stops partway is kept. When a chat stops downloading partway, as a long Twitch VOD's sometimes does with "service error", the chat column and the strip beside the transcript keep what came in, and the header says why, with Try again to fetch the rest from where it stopped; before, it disappeared and came back only while Try again ran.
  - Chat downloads retry a refused part. A part of the chat that Twitch or Kick refuses for a moment is asked for again, for about half a minute, before the download stops.
  - Twitch chats finish at the VOD's end. Their last messages can run a second or two past the video, and Twitch refused every request past the end with "service error", so the download stops where the video does.
  - The window shows promptly at start. It sometimes stayed empty for about two minutes when VODscribe started.

## 0.5.1 — 2026-10-23

- I and O set where the selection starts and ends, as in video editors: I at the playhead is its start, O its end. With nothing selected, I selects from the playhead to the next cut (or the end), and O back to the cut before (or the start). Put past the other end, the two swap, so the selection runs between them. B, C and (in an edit) Delete then act on it as on lines selected in the transcript.
- Press and hold the speed button under the player for a menu of the speeds, the current one ticked: let go over one to play at that speed, or anywhere else to leave it as it was. A click still steps to the next speed.
- Double-click a search result to see it where it was said: it plays, as a click does, and the VOD opens in the results' place with its transcript scrolled to that line (or, for a chat match, to that message in the chat), lit for a moment. Your words stay in the search box: click in it, or change them, to see the results again.
- Back and forward know your searches: leave a search's results (double-click a result, open a VOD, clear the search box) and Back brings them back as they were, with the same words and filter, scrolled where you left them. A VOD removed since has no matches there.
- The transcript follows the video as it plays: the line being said is lit up and kept in view, the page moving on once the line nears the bottom rather than with every line. Scroll the transcript yourself and it stops following; Follow along, at the bottom of it, goes back to the line playing and follows again, as does a click on any line.
- Pointing at the timeline marks the same moment with a thin line on the strip beside the transcript, and pointing at a line of the transcript or a chat message marks its time on the timeline.
- Fixes:
  - After a click on the timeline, the time by the play button no longer flicks back to where the video was while the picture catches up: it shows the new time at once and stays on it.
  - Moving around a video while it plays (a click on the timeline, the arrow keys) no longer flashes the Play button for a moment: it goes on saying Pause.
  - The time and frame count under a Twitch video no longer jump back and forth about once a second while it plays.

## 0.5.0 — 2026-10-22

- VODs and edits open in one player: the same picture, timeline, controls, keys, transcript and clip bar, each doing what it can (an edit's pieces move and resize; a VOD stays whole). Edits gain what VODs had, below.
- New keys: C makes a clip (it was E; E now renders an edit), Shift+C turns captions on or off (it was C), and Shift+M mutes. Letters on their own act on the video; with Shift they're the player's own.
- Video fetched from Kick, Twitch and YouTube for clips and edits is kept only while an edit uses it: the rest is deleted about an hour after its last use (it was kept up to 30 days), and fetched again if a clip needs it later. Settings → Storage → Fetched video shows how much it takes, and deletes what edits don't use at once. Repair VODscribe has moved to Help, beside Reset settings.
- An edit's transcript shows under its player as a VOD's does, with only what the edit plays, and works the same: click a line to play from it, drag across lines or Shift+click to select them. In an edit, Delete then takes the selected lines' stretch out, as any stretch taken out: the piece splits in two there, each part its own band (Ctrl+Z brings it back). A click no longer strikes a line. Shift+click selects in a VOD's transcript too.
- Edits have captions: what's said in each piece, over the picture as it plays, with the CC button and Shift+C as for a VOD. An edit's player also keeps the volume you set, as a VOD's does.
- Edits have chapters and highlights of their own: N and M in an edit, as in a VOD, shown on its timeline and over its transcript. Each stays on its moment of the video, so it moves with its piece; a chapter whose start is cut away starts where its piece plays again.
- In an edit, B puts a cut, as in a VOD: a mark you can move, take away (B on it again, or Delete) or drag off. Delete with nothing selected takes out the stretch between cuts at the playhead: the piece splits there, and those cuts become a real split, drawn as a plain line; with no cuts in the piece, it takes out the piece. With lines selected, B cuts at both ends of them.
- An edit has a clip bar of its own: C makes a clip of the lines selected, or of the stretch at the playhead (between cuts, or its piece), with the edit's chapters and highlights in it. Its clips drag out into a video editor or a folder, go into other edits, open in the editor with a double-click, and leave the bar when their file is deleted outside VODscribe (Ctrl+Z brings them back), as a VOD's do.
- An edit's transcript has chat beside it: each piece's VOD's chat where that piece plays, and the minimap shows how busy it is over the edit. Its header has the line count, the Chat button to hide or show it, and the Timeline button, as a VOD's does: subs, gifts and tips, and the Timeline layers of each piece's VOD, show where they play, and the emotes its chat writes as words show as images.
- A line of the transcript split between two pieces of an edit shows, under each, only the words said there, and the edit's captions likewise.
- A rendered edit has its chapters, as chapters of the video file that players and editors show. It shows as changed since it was rendered only when its video would be different: a highlight or a cut added doesn't count, and a clip opened in the editor isn't made again for one.
- A VOD that's only sound goes full screen too (F, or the button): black, with its captions large in the middle.
- A clip added to an edit arrives whole, as one band on the timeline that moves and goes as one. Double-click it to open it, and its pieces show one by one, to move among themselves, trim, split or remove; double-click one again, or press Escape, to close it. An edit added to another arrives the same way.
- Double-click a clip's name in the clip bar to open it in the editor: trim it, split it or take lines out there, and its file is made again to match. Enter or F2 on its name still renames it (double-click used to).
- A clip, a stretch put in an edit, and a clip added to an edit bring the chapters and highlights in them along, on the same moments.
- Removing a VOD that an edit uses leaves the edit's pieces of it where they are, and asks whether its video goes too. Removed from the library, its transcript and video stay on this computer until no edit uses them, then are erased when VODscribe quits (or else the next time it starts). Removed with its video, only the stretches the edits use are kept, as videos of their own, and the rest is erased at once; if those stretches can't be kept (offline, say), it asks whether to try again, keep the video, or delete it anyway, leaving gaps in the edits.
- In an edit, a piece whose video file you deleted outside VODscribe shows striped in the timeline and plays and renders as black and silence, rather than stopping the edit from rendering.
- The time under the player, as a clock or by frame, is the frame on screen: after a jump it changes as the picture does, and the frame number is the one you see.
- Fixes:
  - A VOD opened again after an edit started at its beginning, not where you'd left it.
  - On macOS, clips of VODs from Kick, Twitch and YouTube, and edits with pieces of them, couldn't get their video ("Couldn't get this video"): the video reader didn't trust the sites' certificates.
  - Undoing a cut, chapter or highlight made before you deleted a clip's file outside VODscribe brought the clip back with it. The clip going is now its own step: undo brings it back (made again), and the next undo takes back the mark.
  - A stretch pulled out of the window with Clip and let go the moment it left could stay as a clip, with its file, when the file had already been made; it goes now.

## 0.4.1 — 2026-10-19

- Settings → Help has Reset settings: every setting in Settings back as it started, with your library, transcripts, clips, edits and videos kept.
- On macOS, if it asks to find devices on your local network, it now says why: a site's video player looking for a TV to play on. VODscribe works the same if you don't allow it.
- More is done from the keyboard: Enter renames the selected chapter or highlight, and Enter or F2 renames a clip; in an edit, Ctrl+← and Ctrl+→ (⌘← and ⌘→ on a Mac) move the piece at the playhead earlier or later.
- The keyboard button lists every shortcut, Escape, undo and redo among them, and an edit has its own list.
- In an edit, pointing at Remove lights up, in red, the piece it would take out.
- A clip whose file you delete outside VODscribe (in a file manager, say) leaves the clip bar too.
- Fixes:
  - Videos at 23.976, 29.97 or 59.94 frames a second showed one frame twice every few minutes, and stepping frame by frame drifted.
  - A chapter or highlight taken back with Escape left nothing to redo.
  - Removing a VOD while its clips waited to be made could still download them, leaving their files behind.
  - On Windows, a clip deleted while an edit was rendering from it kept its file.
  - Settings and other panels opened over a video playing in VODscribe's own player were hidden behind the picture, as was the timeline's time under the pointer.
  - The playhead could flick back to a moment already passed.
  - Sound could click while playing in VODscribe's own player.
  - Captions blurred at 125% or 150% display scale, and a very long word ran out of them.
  - The GPU add-on's progress bar could stay up after it had installed.
  - On Linux, a sound-only file played from its last second could stay "playing" for good instead of ending.
  - On Linux, seeking in a Twitch VOD could freeze the whole desktop (GNOME) while its sound played on.
  - Dragging a clip out of the window paused at its edge before the drag began, and letting go then dropped nothing.
  - A clip dragged out of the window and back in couldn't be dropped on an edit or the clip bar.

## 0.4.0 — 2026-10-18

- Edits: put clips and stretches of your VODs together into one video. An edit sits in the library's list beside your VODs; drop a clip, a stretch dragged from a timeline, or the Clip button onto it, or use a clip's "Add to an edit". In an edit, drag pieces to reorder them and their edges to make them shorter or longer, split at the playhead (B), click lines of the transcript to strike them out, and render it to one video (E). What's put in an edit is its own copy.
- Clips: Clip (E) makes the lit-up stretch a clip (with no cuts, the whole video), a pill in the clip bar under the player: play it, rename it, save it, add it to an edit, or drag it into your video editor. Drag the Clip button, or Alt-drag (Option on a Mac) a stretch of the timeline, to take it straight out.
- Clips and edits can be made as MOV (DNxHR video, PCM sound), the format video editors take best: Settings → Clip format. DaVinci Resolve on Linux needs it, and says so once.
- Chapters and highlights on the timeline: N starts a chapter and M marks a highlight (M, as in video editors), each with a title to write. Chapters head the transcript and copy as YouTube chapters. Pressed by mistake, Escape takes it back. Muting is now the speaker button's alone.
- Undo and redo (Ctrl+Z and Ctrl+Shift+Z, or ⌘Z and ⇧⌘Z) for edits, marks and the clip bar.
- Back and forward (Alt+← and Alt+→, or ⌘[ and ⌘]) between the VODs and edits you've opened, each as you left it.
- VODscribe's own player plays your files, downloaded videos and edits, on Windows, macOS and Linux: smooth, frame-exact (, and . step a frame), with captions over the picture. Videos without sound can be added.
- YouTube's and Twitch's players keep the playhead in step: at other speeds, after seeks, and while Twitch reloads a long VOD.
- A copy of your library is kept before each upgrade of its format (for 30 days), and if the library won't open, VODscribe says so and offers a way out.
- Files you made and no longer use don't pile up in Videos/VODscribe: a clip's earlier file goes when it's resized, and an edit's when it's renamed and rendered again, unless you dragged that file into another app.
- Fixes:
  - Twitch's playhead jumped back while playing or after a seek.
  - Removing a VOD, or deleting its downloaded video, didn't stop what was still using it.
  - Adding several files at once could fail with "database is locked".
  - Installing a new version over an old one on Windows could offer to delete your library.
  - Quitting left downloads and transcription running.
  - Error messages showed your home folder's full path.
  - A file ffmpeg can't read passed as silent instead of failing.

## 0.3.0 — 2026-10-15

- VODs from other sites: paste a link from any site the video downloader knows (Dailymotion, SoundCloud, Bandcamp and well over a thousand more), not only Kick, Twitch and YouTube. Their video, or audio, is kept on your computer to play in VODscribe, in a format your computer plays, up to 720p. Settings → Storage chooses 480p to 1080p and shows the space they take; the crossed-out camera in its row deletes the video and keeps the transcript. Sites that need you to sign in aren't supported.
- Twitch clips play, and show the chat from the broadcast they were cut from, while Twitch still has it.
- Kick and Twitch chats download 3 to 5 times faster.
- YouTube chat shows how far it has got and appears as it downloads, and removing the VOD stops it.
- Transcripts fill in steadily while they're made, and pausing or quitting loses at most half a minute of work.
- Remove, Cancel, Transcribe again, Free up space and Remove GPU add-on ask first again. They had stopped asking, and went ahead on the first click.
- Audio alone (a podcast, a song, an audio file) plays in a slim bar instead of an empty video frame.
- Links and files being added show in the library right away, with a spinner, and ✕ cancels one.
- 7TV, BetterTTV and FrankerFaceZ emotes load faster, and a provider that can't be reached isn't waited on again for a few minutes.
- VODscribe won't follow links to this computer or your local network.
- Needs macOS 12 or later, as it already did in practice; older Macs are told so at install.
- Fixes:
  - The first second or two of FLV files was left out of the transcript.
  - Chat or a thumbnail still arriving for a removed VOD could land on the next one added.
  - A YouTube chat could fail when its transcription finished first.
  - Stop, Pause and Remove could miss a VOD that had just started transcribing.
  - Switching VODs could briefly show the previous one's transcript, with its chat timeline at the wrong scale.
  - Two quick changes in Settings could be saved out of order.
  - Timeline layers that failed to load could be overwritten.
  - On Linux, a link dropped onto a player opened in the player instead of being added, and the drop overlay could stay on screen.
  - Stopping or removing a download could leave partial files behind.
  - A rare crash on an unusual upload date.

## 0.2.1 — 2026-10-14

- Every version's changes are on vodscribe.com/releases. The version number in the sidebar opens this version's, and the update notice has a "What's new" link to the new one's.
- Settings has a new Appearance section. Its theme chooses System (as before), Light or Dark; on Windows and macOS the title bar follows.
- Chat can show 7TV, BetterTTV and FrankerFaceZ emotes for Kick and Twitch VODs (Settings → Appearance): the channel's own and the global ones, as most viewers of big channels see them, with "zero-width" emotes (a hat, a spin) drawn over the emote before them. Each is off until you turn it on, since it means contacting that service; drag them to choose which wins when two have an emote of the same name. Chat already in your library shows them too, and the Timeline panel's pills use their images.
- The timeline strip beside the transcript appears as soon as chat is in, even before the transcript has its first line, and scrolls through the part still waiting to be transcribed.
- Clicking or dragging on the timeline strip centers that moment in the view, so a moment you aim at is in plain sight; before, it landed just under the header, and its event marks sat slightly early. Dragging the box moves it smoothly with the pointer, also across stretches without speech, where it used to jump and stall, and with chat shown such stretches scroll by minute.
- Settings and the search's From filter open above everything, like the Timeline panel, so a playing video or a short window can't cover or cut them off.
- Twitch bits cheered with newer cheermotes, such as PrideCheer, count as bits: each chat fetch asks Twitch for its current cheermotes rather than relying on a built-in list. Chats fetched before keep how they were counted.
- Faster with big chats: searching one VOD of a large library, scrolling and dragging the timeline strip through busy chat, fetching a chat again (which used to freeze the app for seconds), and removing a VOD. A one-letter search now finds that word, rather than every word starting with the letter.
- A link pasted while dropped links or files are still being added waits its turn, and the errors of both show together, instead of the Add button coming back early.

## 0.2.0 — 2026-10-13

- Chat: for Kick, Twitch and YouTube livestreams, the chat replay sits beside the transcript, each line with the messages sent while it was said, emotes and all. Hide it with the Chat button. It's fetched in the background, shows as it arrives, and carries on where it stopped if interrupted.
- Search covers chat too. The From button by the search box chooses audio, chat or both, and this VOD or all of them; choosing All VODs keeps it there as you switch VODs.
- A timeline beside the transcript shows how busy chat was over the whole VOD. Click or drag on it to go there.
- Timeline layers mark the moments you care about: laughter, hype and "clip it" to start, or any words and emotes, for every channel or one. Up to three show at once, and their messages are highlighted in chat.
- Subs, gifts and tips (bits, KICKs, Super Chats and memberships) are marked in chat, and can be shown on the timeline, stronger where more money changed hands.
- Long VODs with busy chats open, scroll and jump around quickly.
- Removing or re-transcribing a VOD shows that it's under way, and the rest of the app keeps working meanwhile.
- No white flash when the app opens.
- Fixes:
  - The GPU add-on's progress shows when Settings is reopened mid-download.

## 0.1.3 — 2026-10-13

- Setup and the GPU add-on downloads have a Cancel button. Tools and model files that finished stay; the GPU add-on's own pack starts over.
- The GPU add-on is smaller: it now contains only ONNX Runtime and NVIDIA's libraries, since the speech-recognition library ships with the app. It downloads again once after updating.
- Settings has a Help section with where to report problems, and the website answers the same question.
- Under the hood: a weekly check that every file setup downloads is still available where it's expected.
- A YouTube download that the site refused is tried again from a fresh lookup before it's reported, since YouTube sometimes refuses the first.
- VODscribe's code is public, under the Functional Source License (source-available; Apache 2.0 two years after each release).
- Downloaded installers carry the version in their file name, like VODscribe-0.1.3-windows-x64-setup.exe.
- A copy that wasn't installed from a package (built from source, say) says so when asked to check for updates, instead of an error about platforms.

## 0.1.2 — 2026-10-12

- Downloads with several files show which one is under way, like "(3 of 5)".
- Settings no longer scrolls sideways.
- Download sizes are exact.
- Under the hood: SvelteKit 3 and more tests.

## 0.1.1 — 2026-10-12

- Fixes YouTube and Twitch playback in the installed app.
- Linux downloads are .deb and .rpm only.
- Opening VODscribe twice brings up the open window.
- Downloads work on Windows for users with non-ASCII names.
- Several smaller fixes.

## 0.1.0 — 2026-10-12

First release.
