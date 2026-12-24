# Files' tests

- `tests.rs`: a file the app couldn't delete is kept in a list, tried again, and deleted only while it's still the file listed; one being replaced is in a list of its own, so an older version can still read the first.
