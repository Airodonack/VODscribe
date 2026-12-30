# The GPU add-on's tests

- `tests.rs`: the specs of `gpu.rs`: the card the driver tells of, which pack is installed, an install refused, stopped or counted across its files, its libraries flushed to the disk, and removing it.
- `install.rs`: the specs of `install` carrying on: what an install left is taken up by the next, a damaged download is never unpacked, a part whose libraries changed is unpacked again, a link is never written through, and another version's staging starts over.
- `downloaded.rs`: the specs of `downloaded`, what an install wouldn't download again, and of a removal ended partway.
