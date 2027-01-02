# Changelog

What changed in each release, for people who use VODscribe. The entry for the version being released is also the release notes in `latest.json` (`scripts/release.py` reads it), so write it for them, not for developers. The newest release is first; a version still being worked on is marked "(unreleased)". An entry opens with two or three plain sentences on what's new, as you'd tell a friend, then its changes. Each change opens with a headline of six words or fewer (eight when a feature's name takes two), a plain statement ending in a full stop with no colon, dash or parenthesis, then one sentence of detail (a second only for a key, a menu name or a limit). A change goes beside the others about the same part of the app (the player and its timeline, clips and the editor, the transcript and search, chat, chapters, highlights and VODscriptions, the library, settings and privacy, the website), the bigger first, and the fixes under the closing "Fixes:" are grouped the same way.

## 0.7.5 (unreleased)

Clips now resize by dragging their edges, whole VODs and edits drag out of the library as files, and search finds words said apart. Podcasts and your own sound files play in VODscribe's own player, other sites' videos start sooner, and Remove says what stays and what goes before you press it. Two things to know first: your library is upgraded for this version, with a copy kept to go back with, and one with a folder inside it linked to another disk won't open till that's put right, which support can help with.

- Sound-only VODs play in VODscribe's player. So do an MP3 or other sound file of yours, and a podcast from a site without its own player, which plays as it comes in.
- Other sites' videos start sooner. What the site said when you added the VOD is used again, or it's asked while you read the note about downloading.
- Kick clips play and transcribe. Add one by its link, to watch, clip and transcribe as you do a VOD.
- Twitch's muted parts are marked. The timeline draws slanted lines over them, as what's downloaded once they're muted is silent there.
- The timeline's thumbnail follows slow pointers. Zoomed in, it shows the exact frame under one that moves slowly, not only once it rests.
- Clips resize by their edges. Drag an edge of a clip's pill, or of a clip in an edit's timeline, without opening it.
- VODs and edits drag out together. Pick downloaded VODs, your own files and rendered edits in the library, or drag the open VOD by Show in folder.
- Show in folder says it's copying. On an exFAT drive that takes minutes for a long edit, and nothing said so.
- Edits open under a carried clip. Hold it still over an edit in the library, then drop it on the edit's timeline or clip bar.
- The library scrolls while you drag. Hold clips, stretches or VODs near its top or bottom to reach another edit.
- Search finds words said apart. Typing `eagle landed` finds "the eagle has landed" too, below the exact matches, and quotes still find only the phrase.
- Everyday phrases are found faster. This is for a big library, and words as common as "you know what".
- Speech recognition downloads only when needed. Your first transcription asks, and can use your processor or your graphics card.
- Edits can transcribe what they use. Press Transcribe in the edit's transcript, even for a VOD you've removed.
- Transcribing uses footage already downloaded. A stretch whose video is here for an edit or a clip downloads nothing.
- Removed chapters stay out of edits. A chapter or highlight taken out of an edit doesn't return with more of its video, and Put back, under the list, returns it.
- Links with a time open there. Paste or drop one from YouTube or Twitch, such as YouTube's Share gives.
- Remove says what stays and goes. Of a file you added, its second button now says it deletes the transcript, as the file always stays.
- New VODs keep their files together. Each VOD and edit added from now on has a folder of its own in VODscribe's.
- Your library from before is kept. Older versions can't use yours properly after this one, so a copy to go back with stays until you delete it in Settings › Storage.
- Settings shows what deleted clips take. Their files, kept so undo can bring them back, can be deleted sooner in Settings › Storage.
- Linked library folders aren't opened. When a folder of the library's videos or clips is a link to another folder, VODscribe says so at start, and how to put it right.
- Quitting waits for your last change. If your library's disk doesn't answer, the window stays and says so, and Quit anyway leaves without the change.
- More keys can be changed. Settings › Controls now has those that move a VOD or edit up and down the library, rename a clip, and add what's picked to an edit.
- Updates download by themselves. VODscribe says when one is ready, and restarts for it only when you say so.
- Fixes:
  - A VOD you add is selected. It opened, but Ctrl+click (⌘-click) on others could leave it out of what Remove takes.
  - Failed removals are all named. Of several VODs or edits that couldn't be removed, only the last was.
  - The frame counter runs while stepping. It stood still until you let go of , or . held down.
  - Stepping goes on from the playhead. With a chapter or highlight clicked and played on from, , and . jumped back to it and moved it.
  - Enter presses buttons reached with Tab. With a chapter or highlight selected, it opened the title instead.
  - VODs added again start without marks. Chapters and highlights from before one was removed still showed, and couldn't be changed.
  - Pressing M twice makes one highlight. Pressed quickly, M or N made two on the same frame.
  - The piece you click is picked. On an edit's timeline, Ctrl+X (⌘X) still asked you to select something, and Delete could take the piece before it.
  - Links to removed VODs turn gray. In an edit, clicking one closed the edit, and one VOD could have several.
  - No wrong picture as VODs open. On a slow computer, the very first frame could flash before the one where you left off.
  - Transcribe again asks only when possible. With part of a finished VOD being transcribed again, T asked whether to replace it all, then refused.
  - Skips don't show the old time. Playing from YouTube or Twitch, it could come back for a moment, or the time stood still when played again from the end.
  - Less movement where you've asked. With reduced motion set on your system, reordered rows and what you drag no longer slide or fly, and a progress bar that can't say how far it is fades slowly.
  - The picture shows behind a dialog. Settings opened before a video's first frame left the player black till they were closed.
  - Skipping ahead stops at the end. Near the end of a YouTube or Twitch VOD, L or → put the time past it, where M and N were refused.
  - Pause right after a jump holds. YouTube could lose it and play on.
  - Twitch starts once it fits. On a Mac, its player had to be told again after it had been too small to start.
  - Timeline thumbnails no longer stay missing. Quitting while they were being made could leave gaps for good.
  - MP3s show their true length. Some don't say it, and got a timeline too short or too long, where jumping ahead could stop them.
  - Ogg radio recordings play whole. One made of a stream for each song showed only the last song's length.
  - Older voice recordings can be transcribed. WAV files with ADPCM or GSM sound, and Ogg files with Speex, played but had no waveform or transcript.
  - Podcasts with covers download only once. One whose cover came with its sound was downloaded a second time, and showed a still picture.
  - Failed clips aren't hidden by others. With several stretches picked, C kept quiet about one that couldn't be made once the rest were.
  - Ctrl-click adds to the open row. After a box drawn over nothing in the library, it picked the row clicked alone.
  - Clip drags every stretch you picked. With several selected on a VOD's timeline, dragging the Clip button took only the one at the playhead.
  - Only still presses lift a stretch. On the picture, one that moved slowly or ended off it picked the stretch up too.
  - Dragging names a clip that failed. With one among those picked, nothing went out and nothing said why.
  - An open clip's stretches drag out. Several picked in a clip open in the editor gave another app no files.
  - Quick trims are no longer dropped. An edge grabbed right after another piece was trimmed in the editor was let go of by itself.
  - Dragging a stretch again keeps it. Picked up while another app was still getting its clip, or made a clip with C meanwhile, it could be lost.
  - Slow Macs give Twitch its time. VODscribe could say to press Play in its player while that was still loading.
  - Dropped stretches stay with their VOD. Several dropped on the clip bar could go to another VOD you opened right after.
  - Edits open when you switch fast. Back at one still opening, its player could stay shut and say it was closed.
  - An edit opens during a search. The window stood still until a long one was done.
  - Videos moved behind a link play. With a file moved to another disk and a link left in its place, a VOD was there and never played.
  - Renamed clips keep their names. Dragged out or shown in its folder, one still went by its VOD's date, title and range.
  - Renaming a clip keeps your place. After Enter or Escape, the keyboard's focus was on nothing.
  - Pasting a dragged-out clip can be undone. It went on the clip bar, but was said to be there already.
  - Dragging many clips out stays smooth. With the library busy, the window could freeze for seconds.
  - Show in folder holds nothing up. On an exFAT drive, where it copies the clip, all else waited until that was done.
  - Copies cut short don't pile up. After a crash, one being made for Show in folder stayed on an exFAT drive for good.
  - Marking a clip doesn't restart it. A highlight or a cut added while it was being made began it again.
  - Cancel stops a paste being copied. It did nothing until the clip's whole file was there, a while on a slow drive.
  - Undo restores a deleted clip's file. If the clip's video isn't on your computer, the file is kept until undo can't bring it back or VODscribe next starts.
  - Undo brings back a lost piece. A piece whose video was deleted or moved, taken out of a clip, took the clip's old file with it, and undo had nothing to show it from.
  - Undo keeps later changes made elsewhere. Undoing a clip's rename on the clip bar could also take back what was changed in the editor since, and Redo didn't return it.
  - Deleting mid-drag keeps the dragged file. A clip or edit deleted while it was being dragged into another app took the file that app was given with it.
  - Clips copied out leave nothing behind. On macOS and Windows, a clip or edit once dragged into an editor kept a full-size file in the library's folder each time it was then copied out and made again.
  - Remove can delete a whole clip. Taking all of a clip out in the editor deletes it as Delete does, undone in one step, rather than leaving its file behind.
  - Remove takes short stretches with the rest. All of an edit picked between its cuts, the first stretch a frame long, was refused with "Nothing of the edit plays there."
  - Lines cut in edits read right. In a language without spaces they gained some, and a line you had corrected went back to the old words.
  - Long silences no longer shift the sound. In a .ts file whose sound stops for over ten seconds, playback, clips and transcripts were off after it. Transcribe again puts old lines right.
  - Subs in edits keep their colour. On the minimap they and gifts were gray, even with all of an edit's VODs from one site.
  - Hidden layers go at once. While a VOD's chat came in, one hidden or changed on the timeline took up to 5 seconds.
  - Emotes stay as VODs change. Those in the Timeline panel turned to words for a moment, and an edit read its VODs' whole chats again at any VOD's news.
  - Clips of sound alone keep their silence. One that started where a file has none yet began with its first sound instead.
  - A selection is transcribed only once. T pressed again on one that cut through lines did it a second time.
  - Short stretches of files start sooner. All of a file's sound was read first, minutes for a long one.
  - Q&A no longer comes as `Q<unk>A`. Signs the speech model can't write are left out; Transcribe again puts old transcripts right.
  - Downloads cut off partway say so. They named a missing file, or the same error hundreds of times.
  - Links to YouTube clips are refused. One was added but couldn't be played, so paste the link of the video it's from.
  - Chat replays aren't cut short. An odd answer or message from Kick or Twitch could end one partway, and it passed for whole.
  - Older Kick chats read in order. In one fetched before 0.7.4, the messages of a second were the wrong way round.
  - Every flag shows in chat. England's, Scotland's and Wales's came out as a plain black one.
  - Gifted subs aren't counted twice. Two gift bombs by one Twitch viewer within seconds added up to too many.
  - Kick VODs aren't mistaken for subscriber-only. A network's sign-in page answering in Kick's place made one look so.
  - Chapters you move no longer double. Putting the same part of a video in an edit again brought back those you had moved or renamed there.
  - Trimmed chapters stay with their piece. Once its start was trimmed off, one could jump to an earlier piece of the edit.
  - Repeated moments don't pile up marks. In an edit that plays a moment twice, each cut, chapter or highlight added at its second play left one more on its first.
  - VODscriptions stop at the VOD's end. Chapters, highlights and lines past it were listed, and played nothing.
  - VODscription chapters keep their letter emoji. A chapter's 🅰️, 🅱️, 🅾️, 🅿️, Ⓜ️ or ℹ️ was left out when its file was imported.
  - VODscription files with empty fields import. A file with a line's words or a highlight's cast written as null was refused.
  - VODscriptions' impossible start times are ignored. A file that said a VOD started on February 30, or at 25:00, gave it a start on another day.
  - Quitting leaves no empty files. On a Mac, a clip dropped in a folder and still being made left one if you quit.
  - VODs keep trying for their pictures. One its site refused once, or an older one when you were offline, never got its picture.
  - Files that won't open say why. One another program holds, one you may not read, or one still being recorded or copied was said to have no picture and no sound.
  - Unreadable file names are pointed out. On Linux and Windows, one among the files you dropped kept them all out, with nothing said.
  - Mac zips give only their videos. Dragged out of one, the hidden file beside each video was received too, and failed.
  - Setup finishes on Windows. The GPU add-on or the speech model could fail at the very end with "Access is denied".
  - Updates are offered without a library. If yours won't open, needs a newer version or isn't set up yet, that screen has them too.
  - Repair goes on past a locked folder. Downloads it had already deleted were still taken to be there.
  - Screen readers speak more errors. Those of transcribing, setup and updates were only shown.
  - Message boxes say VODscribe on Linux. Their title was "vodscribe".

## 0.7.4 — 2026-12-29

VODscribe now picks up where it left off: after a restart downloads go on and renders start again by themselves, and transcriptions wait out a lost connection instead of failing. The rest is several hundred fixes, many of them to keep your clips, edits and transcripts safe when a disk is full, a drive is away or you undo in a hurry.

- Unfinished work resumes after a restart. Video downloads and the GPU add-on carry on where a quit or a crash stopped them, clips and edits being made start again, and links still waiting their turn are added.
- Transcriptions wait out a lost connection. They say so and go on by themselves once it's back, or once a full disk has room, instead of failing one after another.
- Captions come as a VOD transcribes. They no longer wait until all of it is done, and the transcript's first lines show sooner.
- Paste several links at once. Each is added, and those that fail are named and stay in the box.
- Try again where something failed. Footage an edit couldn't get and a chat replay that wasn't ready yet have Try again, and T goes on with a transcription that failed or was paused.
- Failed clips and renders say why. A message gives the reason wherever you are by then, not only a sign on the clip.
- Delete video works during a transcription. The transcription stops first, and what's transcribed so far stays; removing the VOD ends it too.
- Remove takes every row picked. With several VODs or edits picked in the library, the trash button or right-click menu of one removes them all and says how many.
- Updating asks before interrupting a render. Update and restart says what starts over, and which files from other apps you'd have to drop again.
- Delete all VODscribe data at once. The button in Settings › Help lists what goes, and video files you added from your computer stay.
- Fixes:
  - Double-clicking a VOD opens it. The second click closed it again, and a Ctrl+click (⌘-click) beside a row's buttons let go of what was picked.
  - Large libraries stay quick. With hundreds of VODs, or in an edit of long ones, a change could hold the window for seconds, and a long download read gigabytes off the disk over and over.
  - Kick VODs come with their details. Older ones could lack their title, length and chat, and one still live went in cut short; it's now refused until the stream ends.
  - Fewer pictures and waveforms are missing. A VOD added while its site was busy never got its picture, and thumbnails over the timeline or part of a waveform could stay away.
  - Videos dropped from apps aren't lost. One that couldn't be added, with the disk full, say, was deleted, and of many dropped at once some were left out or cut short.
  - Deleting says what goes and stays. Remove said the files of a VOD's clips stay in your Videos folder, though they're deleted, and Settings counted received videos it doesn't delete.
  - Edits survive removed VODs and videos. Their chapters, highlights and cuts could go with the VOD, and deleting downloaded videos could take footage no site had any more.
  - Failed removals remove nothing. With the disk full, Remove could delete a VOD's clips and then fail, and a clip that couldn't be deleted came back without its file.
  - Deleted videos leave no files behind. A removed VOD's video could stay on the disk or still be downloaded, and files of clips could stay for good after a crash.
  - VODs added again come back whole. One could vanish from the list until the next start, stay black in the edits that use it, or miss its VODscription.
  - Your own files stay put. VODscribe could delete or replace a file of yours in one of its folders, or in a folder of yours that one of them linked to.
  - Play works where it did nothing. While a site's player loaded, after a failed download or with the downloaded video gone, it was ignored or left a black box.
  - Twitch no longer freezes VODscribe on Macs. As a VOD started, Twitch's player could stop the whole window.
  - The playhead stays put. It went back when dragged to a video's end or at quick presses of an arrow, moving it could start a paused YouTube VOD, and a finished download could jump back to a line clicked earlier.
  - The player's keys act once. Space or F held a moment too long went on and off over and over, and once you'd dragged the volume, Space did nothing.
  - The zoomed timeline no longer jumps. Zooming out went back to the playhead, a cut dragged near the end could land far from where you let go, and sounds were drawn a little late.
  - Seeks show the right frame. In H.265 videos, stretches downloaded from a site and screen recordings that stood still, seeks and thumbnails could show a later picture and clips start late or black, and a VOD could play another's picture from its clip bar.
  - Sound, picture and transcript line up. Sound that starts late or has a gap came early, in clips and edits too, and a file with several sound tracks could be transcribed from the wrong one; Transcribe again puts old lines right.
  - Phone videos show upright. They played on their side, and an edit starting with one came out wide; render it again to put it right.
  - More videos play and make clips. Recordings without a length or a picture, .ts files and some sites' videos wouldn't open or gave clips with no picture, and Linux's file picker hid names with a capital .MP4 or .MOV.
  - Downloaded videos play to their end. Their last moment could be cut off at the length the site gives, and one played as it came in could go silent, or stop where the download had been.
  - Links open in your browser. Some opened with the middle button or from the right-click menu took over VODscribe's own window, with no way back.
  - Dragging works in more places. A stretch stopped at a site's player, files dropped on the window while a clip was on its way were ignored, and on Windows nothing went out with the mouse's buttons swapped.
  - Dragged clips arrive as they should. One could go out as another clip or under the wrong format, and on Linux land nowhere or be deleted as the other app took it.
  - Clips no longer wait for nothing. One could show as being made with nothing making it, or wait for a VOD's whole video when its own part was already in.
  - Clips carry the right date. An evening stream's could be dated the day after, a Kick VOD's had no date, and an edit of one piece went out under its VOD's name.
  - Clips survive a missing drive. With the drive of their files away, clips left their bars, and an edit rendered again could turn black; a drive lost partway could leave a clip cut short and marked ready.
  - Clips outlast deleted videos. Changing a clip whose video was gone could replace it with black and silence; it now says so and keeps the clip from before.
  - Cut clips always reach their paste. One could be lost for good if the next copy failed, its stretch was dragged, or other clips were still being made.
  - Files other apps use stay. A clip dragged into an editing app while the disk was full lost its file once you deleted it in VODscribe.
  - Undo takes back the right change. Pressed quickly, or with something else on screen, it could undo another, and bringing in a VODscription emptied it.
  - Delete and Ctrl+X take what's shown. Pressed right after an undo or a cut in an edit, they could take out other footage too (⌘X on a Mac).
  - Edits keep their last rendered video. Stopping a render, or one that failed, hid it until the next, and an edit still said Rendered after a chapter changed.
  - Long edits render on Windows. One of more than about thirty pieces failed at once.
  - Edits show their captions and waveforms. One open while its VODs were transcribed kept the old ones, and one of VODs not transcribed read as if nothing were said.
  - Chapters and highlights keep their place. Moved, pasted or trimmed in an edit, they could double, jump back or vanish, and in a video file hidden ones couldn't be shown again.
  - Edits get what you paste. A clip changed in the editor could go in without its changes, and a piece you dropped could land one place off.
  - Edits are exact to the frame. A single frame couldn't be removed, trimming a short piece made it half a second long, one of many pieces ran on by up to a second, and one starting with a screen recording could lose frames.
  - Titles being written are always kept. A chapter's title or a highlight's note was lost when you clicked another VOD, and Escape saved an edit's half-typed name.
  - The transcript keeps your place. Lines coming in, a resized window or a change to an edit could move it, and with chat shown it followed along every few lines instead of once a screenful.
  - Rows say how VODs are doing. One transcribed in full could still say Failed, one just paused could say 100%, and the progress lagged behind.
  - Cancel and Stop aren't ignored. Pressed just as something began or ended, or while the speech model or a drive didn't answer, they did nothing.
  - New transcripts read and search better. Numbers ran into the word before, so a search missed them, and the last word before a pause stayed up; Transcribe again puts an old one right.
  - Search results match your search. The last one's could show under the new words or outlive them, and a match could open out of sight or at another message.
  - Search misses less. Korean and Greek words, newer emoji and names with quotes weren't found, and VODs transcribed only in part weren't mentioned.
  - Unfinished searches no longer close VODscribe. One with OR or AND right before a closing bracket did, as when you deleted a word to type another.
  - Your transcript isn't replaced unasked. With Use it chosen in Settings › Privacy, Refresh details put a VODscription over one made here, and a Space meant for typing could accept an offer.
  - Corrected words show in captions. Captions and search went by the words as first heard, not as a VODscription corrected them; import it again to put old captions right.
  - Transcribing in parts keeps every word. Two parts asked for together could lose or repeat the words where they met.
  - A lost drive keeps your transcript. When a file's drive went away partway, the VOD was marked transcribed and its old lines after that were deleted.
  - Chats come in whole. Long Kick chats lost messages, a YouTube chat the site refused counted as empty, and one stalled chat held up every other.
  - Chats line up with the video. Kick's could be seconds early and read backwards within a second, and YouTube's began with messages sent before the stream; chats already fetched stay as they are.
  - Chat keeps its emotes. Those of 7TV, BetterTTV and FrankerFaceZ could show as words for a day, or be another channel's in an edit.
  - Names are easier to read. Some in chat and VODscriptions, and some badges, were too pale or too dark for the theme, and a title cut short now shows whole when pointed at.
  - Super Chats count what they paid. One whose message starts with a number could count as thousands of dollars on the timeline, and words and emotes could count as bits.
  - Streamer cards and VODscriptions fail less. A link listed twice stopped every card after it, and a VODscription was refused once a transcription had failed.
  - Short connection drops don't stop downloads. A few seconds offline could fail one, a site gone quiet held up the others, and Retry failed again on a damaged file.
  - Cut-off downloads aren't taken as whole. Where the site or the connection failed partway, a VOD, a clip or an edit could end up with parts missing and nothing said.
  - Downloads go through your proxy. With one set, footage, chat, emotes and setup could go past it or fail; one VODscribe can't use is now named, never bypassed.
  - Video downloads check who sends them. With an FFmpeg of your system's older than version 9, someone in control of the network could swap the footage; VODscribe now downloads its own for this.
  - Encrypted streams reach no local addresses. A site's stream could send VODscribe to addresses on your computer or local network as its video was downloaded.
  - The keyboard reaches every panel. One opened with a key, such as the search filter, has the keyboard at once, Escape closes only what's on top, and screen readers name each row's buttons.
  - Shortcuts work as you set them. On a Russian or Greek layout, say, Ctrl+Z did nothing, and Reset took back a key you'd given to another action; now it asks.
  - Failures now say why. Setup, a drop or a button in Settings could fail without a word or with only an error code, and in full screen the message was behind the player.
  - Repair and setup leave working tools. Repair asks you to let clips and downloads finish first, and setup passes over an ffmpeg installed as a snap and a Node too old for YouTube; Repair puts an old setup right.
  - The GPU add-on can be removed. Settings had no button for it with the card gone or after a download that failed, and a full disk could be blamed on the card.
  - Settings no longer leaves things out. Privacy lists streamers' cards and emotes among what VODscribe goes online for and, on Windows, the folder of your clips; Updates says how your copy gets new versions.
  - Damaged settings are kept, not overwritten. The file, or that of your timeline layers, is set aside and a message says so; a change that couldn't be saved says so too.
  - Opening right after quitting works. On Linux and Windows, VODscribe opened again while it was still closing, which takes seconds on a busy disk, didn't start.
  - An unreachable library isn't replaced. With its drive away or the disk full, VODscribe offered to start a new one, or showed no window; it now says what's wrong.
  - VODscribe starts with a damaged library. It says so and can start a new one, and a folder without its permissions, or another account on the Mac, no longer keeps it closed.
  - VODscribe starts on a newer library. After you go back a version, it opens and says what doesn't work, and leaves alone a library it could spoil.
  - Upgrades keep your videos and clips. Coming from 0.7.1, a video on a disk that was away could be forgotten, and a clip could get another's file.
  - Power cuts spoil less. A clip, a video or the speech model finished just before one could be left cut short, and a transcription that ended while a busy disk stood still failed.
  - Many rare crashes and stalls are gone. A window across several 4K screens, a drop on an app that was closing, a drive that didn't answer or a refused update could close, freeze or hide VODscribe.
  - Video shows on more computers. On one too slow for a video, the picture froze while the sound went on; on Linux, larger text or an older graphics card left the player black, and on Windows a restarted graphics driver froze it.
  - Middle clicks no longer paste clips. On Linux, one outside a text field put in the clips copied last, and could close VODscribe.
  - Drags from GIMP keep your work. On Linux, an unsaved image dragged onto VODscribe was taken by GIMP as saved, so closing GIMP lost it unasked.
  - Uninstalling deletes nothing through links. On Windows, with the box for VODscribe's data ticked, files in folders it linked to went too; the box now says your library, clips and videos go.
  - Macs need macOS 12.3 or later. On 12.0 to 12.2 VODscribe opened to an error; such a Mac is now asked to update macOS first.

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
