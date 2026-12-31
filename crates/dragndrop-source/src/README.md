# dragndrop-source's code

- `lib.rs`: what every system shares: the files you give, and what you hear back; its tests in `tests.rs`.
- `windows.rs`: OLE's `IDataObject` and `IDropSource`, each file a virtual file beside the file itself.
- `macos.rs`: AppKit's dragging items, each file a file promise beside its address.
- `promises.rs`: a drag's file promises asked for, being written and written, counted under one lock; its tests in `promises/`.
- `placeholder.rs`: the empty file at a promised file's place while it's made, the copy that takes its place, and what goes of those the program's end leaves; its tests in `placeholder/`.
- `kept.rs`: the list, in a file of yours, of what a kill would leave behind.
- `linux.rs`: GTK 3's drag data, the hold while files are made, and apps refused the files; its tests in `linux/`.
- `ark.rs`: KDE's Ark extraction, which Dolphin takes. In `ark/`: `parts.rs`, the copies being written for it, and what goes of one cut short; and the tests.
