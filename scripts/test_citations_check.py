"""Tests for citations-check.py, the check of what comments cite:
python3 -I scripts/test_citations_check.py"""

import contextlib
import importlib.util
import io
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("citations_check", HERE / "citations-check.py")
assert spec is not None and spec.loader is not None
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)

DOCS = {"README.md", "CHANGELOG.md"}


def found(path: str, text: str) -> list[str]:
    return check.problems(path, text, DOCS)


class Refused(unittest.TestCase):
    def test_a_plan_path(self):
        self.assertEqual(len(found("a.rs", '/// Spec (plans/sections-074.md, 2C).\nfn a() {}\n')), 1)

    def test_a_section_name(self):
        self.assertEqual(len(found("a.mjs", "// as sections-074 2A1 says\n")), 1)
        self.assertEqual(len(found("a.ts", "/* walkthrough-0.7.2 step 20 */\n")), 1)

    def test_the_owner(self):
        self.assertEqual(len(found("a.rs", "// The owner's rule.\n")), 1)
        self.assertEqual(len(found("a.rs", '//! "Yes" (owner, 2026-11-11).\n')), 1)

    def test_a_line_citation(self):
        problems = found("a.rs", '/// app clips.rs:744, `delete_clip`: "One only".\n')
        self.assertEqual(len(problems), 1)
        self.assertIn("a.rs:1:", problems[0])
        self.assertIn("clips.rs:744", problems[0])

    def test_a_document_the_repository_lacks(self):
        self.assertEqual(len(found("a.rs", "// a known stall (TODO.md)\n")), 1)

    def test_in_a_block_comment_on_its_own_line(self):
        problems = found("a.ts", 'const a = 1;\n/**\n * Fine.\n * dragout.ts:308 `madeAsWanted`.\n */\n')
        self.assertEqual(len(problems), 1)
        self.assertIn("a.ts:4:", problems[0])

    def test_in_a_svelte_files_markup_and_script(self):
        text = '<script lang="ts">\n  // see vods.rs:12\n</script>\n<p>it\'s</p>\n<!-- the owner -->\n'
        lines = sorted(p.split(":")[1] for p in found("A.svelte", text))
        self.assertEqual(lines, ["2", "5"])

    def test_in_a_python_docstring_and_comment(self):
        self.assertEqual(len(found("a.py", '"""See plans/x.md."""\nx = 1  # main.rs:4\n')), 2)


    def test_the_owner_quoted_with_a_date(self):
        problems = found("a.mjs", '// Owner, walkthrough 2026-11-07: "Shouldn\'t Ctrl-X be cut?"\n')
        self.assertEqual([p.split(": ")[1].split(":")[0] for p in problems], ["cites a private plan", "names the owner"])
        self.assertEqual(len(found("a.rs", "// Owner's call 2026-11-07\n")), 1)
        self.assertEqual(len(found("a.rs", "// Owner's call\n")), 1)
        self.assertEqual(len(found("a.rs", "// as the owner said\n")), 1)
        self.assertEqual(len(found("a.rs", "// Airodonack decided\n")), 1)

    def test_a_walkthrough_with_its_date_or_version(self):
        self.assertEqual(len(found("a.rs", "// seen in the walkthrough of 2026-11-07\n")), 1)
        self.assertEqual(len(found("a.rs", "// the 0.7.3 walkthrough, step 4\n")), 1)

    def test_a_handbook_plan(self):
        self.assertEqual(len(found("a.rs", "// see handbook plan 0.7.4, Global reviews\n")), 1)

    def test_a_test_name(self):
        self.assertEqual(len(found("a.mjs", 'test("the owner\'s examples", () => {});\n')), 1)
        self.assertEqual(len(found("a.ts", "describe.skip('see clips.rs:4', () => {\n  it(`plans/x.md`, f);\n});\n")), 2)

    def test_line_citations_in_other_forms(self):
        for text in (
            "// see clips.rs: 744\n",
            "// see clips.rs line 744\n",
            "// see clips.rs#L744\n",
            "// see Cargo.toml:12\n",
            "// stryker.config.json:12\n",
            "// CHANGELOG.md:12\n",
            "// line 744 of clips.rs\n",
        ):
            self.assertEqual(len(found("a.rs", text)), 1, text)

    def test_comments_past_what_could_hide_them(self):
        cases = [
            ("a.sh", "cat <<EOF\ndon't\nEOF\n# plans/x.md\necho hi\n"),
            ("a.sh", "echo 'a\\'\n# plans/x.md\n"),
            ("a.ts", "const r = /'/; // plans/x.md\n"),
            ("a.ts", "const r = /`/;\n// plans/x.md\nconst s = `x`;\n"),
            ("a.mjs", 'const s = `${f(`${g("x")}`, /\'/)}`;\n/** plans/x.md */\n'),
            ("a.py", "x=1# plans/x.md\n"),
            ("a.rs", "let c = b'\"';\n// plans/x.md\n"),
            ("a.rs", "fn f<'a>(x: &'a str) {}\n// plans/x.md\n"),
            ("a.rs", 'let s = r"a";\n// plans/x.md\n'),
            ("a.rs", 'let s = br"x"; // plans/x.md\n'),
            ("a.rs", "let c = '\\'';\n// plans/x.md\n"),
            ("a.tsx", "// plans/x.md\n"),
            ("a.svelte", "<script>\nconst s = '<!--';\n// x\n</script>\n<p>a</p>\n<!-- plans/x.md -->\n"),
            ("a.svelte", "<button onclick={() => {\n  // plans/x.md\n  go();\n}}>a</button>\n"),
            ("a.yml", "on: push # plans/x.md\n"),
        ]
        for path, text in cases:
            self.assertEqual(len(found(path, text)), 1, text)

    def test_a_heredocs_first_line_and_after_it(self):
        lines = [p.split(":")[1] for p in found("a.sh", "cat <<-'EOF' >out # plans/y.md\n\tit's\n\tEOF\n# plans/x.md\n")]
        self.assertEqual(lines, ["1", "4"])

    def test_comments_of_code_held_in_a_string(self):
        self.assertEqual(len(found("a.mjs", "app.js(`\n  // plans/x.md\n  go();\n`);\n")), 1)
        self.assertEqual(len(found("a.rs", 'let js = r#"\n  // plans/x.md\n"#;\n')), 1)

    def test_a_marker_without_its_reason(self):
        self.assertEqual(len(found("a.rs", "// ffmpeg says \"in.rs:3\" (citations: allow)\n")), 1)

    def test_a_division_is_no_regex(self):
        self.assertEqual(len(found("a.ts", "const h = w / 2; const t = 'it' / 3;\n// plans/x.md\n")), 1)


class Allowed(unittest.TestCase):
    def test_a_field_named_owner(self):
        self.assertEqual(found("a.rs", "struct Rule { owner: usize }\nlet a = Rule { owner: 1 };\n"), [])
        self.assertEqual(found("a.mjs", 'const w = { owner: "the owner", t: "x" };\n'), [])

    def test_strings_are_not_comments(self):
        text = 'let url = "https://example.com//x";\nlet s = "plans/a.md and clips.rs:4";\n'
        self.assertEqual(found("a.rs", text), [])
        self.assertEqual(found("a.ts", "const s = 'a // b clips.rs:4';\nconst t = `x // plans/a.md`;\n"), [])

    def test_a_lifetime_is_no_string(self):
        text = "fn a<'a>(s: &'a str) -> &'a str {\n    // see clips.rs:4\n    s\n}\n"
        self.assertEqual(len(found("a.rs", text)), 1)

    def test_a_raw_string(self):
        self.assertEqual(found("a.rs", 'let q = r#"// clips.rs:4 "the owner""#;\n'), [])

    def test_names_and_symbols(self):
        text = '/// app `clips.rs` `delete_clip`: "One only"; 0.7.1 Fixes: "Undo works."\n'
        self.assertEqual(found("a.rs", text + "// README.md and CHANGELOG.md, at 1:02:03\n"), [])

    def test_a_link_to_another_sites_document(self):
        self.assertEqual(found("a.rs", "// https://github.com/x/y/blob/main/docs/guide.md\n"), [])

    def test_the_marker(self):
        self.assertEqual(found("a.rs", "// ffmpeg says \"in.rs:3\" (citations: allow its own output)\n"), [])

    def test_an_owner_who_is_no_person(self):
        self.assertEqual(found("a.rs", "// keeps the owner of the file\n"), [])
        self.assertEqual(found("a.ts", "// the owner window keeps focus\n"), [])
        self.assertEqual(found("a.yml", "# a GitHub token of the Airodonack account\n"), [])

    def test_the_e2e_reports_folder(self):
        self.assertEqual(found("a.mjs", "// writes into tests/e2e/reports/run.log\n"), [])

    def test_a_readme_in_some_folder(self):
        self.assertEqual(found("a.rs", "// see foo/bar/README.md\n"), [])

    def test_strings_but_test_names_are_not_read(self):
        self.assertEqual(found("a.mjs", 'expect("the owner\'s examples"); /x/.test("plans/a.md");\n'), [])

    def test_a_web_address_with_its_port(self):
        self.assertEqual(found("a.ts", "// served at example.com:8080, at 1:02:03\n"), [])

    def test_markers_are_counted(self):
        markers: list[str] = []
        check.problems("a.rs", "// x (citations: allow a quote)\nfn a() {}\n", DOCS, markers)
        self.assertEqual(markers, ["a.rs:1"])

    def test_shell_variables_are_no_comment(self):
        self.assertEqual(found("a.sh", 'n=${#list[@]}\necho "$# # main.rs:4"\n'), [])
        self.assertEqual(len(found("a.sh", "x=1 # main.rs:4\n")), 1)


def stale(comment: str, **files: str) -> list[str]:
    texts = {f"crates/{name}.rs": text for name, text in files.items()}
    return check.stale_quotes("crates/a.rs", comment, check.Sources({"crates/a.rs": comment, **texts}))


class Quotes(unittest.TestCase):
    CLIPS = "/// Deletes one clip. Its file goes\n/// with `it`, unless it's \"open\".\nfn delete_clip() {}\n"

    def test_words_the_file_doesnt_say(self):
        found = stale('fn a() {}\n/// A clip goes (clips.rs `delete_clip`:\n/// "Deletes two clips").\n', clips=self.CLIPS)
        self.assertEqual(len(found), 1)
        self.assertIn("crates/a.rs:2:", found[0])
        self.assertEqual(len(stale('// clips.rs, `a` and `b`: "Its file … stays"\n', clips=self.CLIPS)), 1)
        self.assertEqual(len(stale('// clips.rs: "gone"\n', clips=self.CLIPS)), 1)

    def test_words_the_file_says(self):
        for comment in (
            '/// (clips.rs `delete_clip`: "Its file goes with it, unless it\'s\n/// \\"open\\"").\n',
            '// app `x`; crates/clips.rs: "deletes one clip."\n',
            '// clips.rs `delete_clip`: "Deletes ... goes with [the clip], unless"\n',
            '// `clips.rs` `delete_clip`: "Its file goes <somewhere>"\n',
        ):
            self.assertEqual(stale(comment, clips=self.CLIPS), [], comment)

    def test_a_file_that_isnt_here_isnt_checked(self):
        self.assertEqual(stale('// youtube.py: "a player response"; CHANGELOG.md, 0.7.4: "Gone."\n', clips=self.CLIPS), [])

    def test_any_file_of_the_name_may_say_it(self):
        texts = {"a/x.rs": "// one\n", "b/x.rs": "// two\n"}
        quoting = lambda name: check.stale_quotes("c.rs", f'// {name}: "two"\n', check.Sources(texts))
        self.assertEqual(quoting("x.rs"), [])
        self.assertEqual(quoting("b/x.rs"), [])
        self.assertEqual(len(quoting("a/x.rs")), 1)

    def test_a_marker_leaves_its_quote(self):
        self.assertEqual(stale('// clips.rs: "gone" (citations: allow as 0.6 said)\n', clips=self.CLIPS), [])

    def test_only_the_quotes_of_some_files(self):
        sources = check.Sources({"x.rs": "", "y.rs": ""})
        text = '// x.rs: "one"\n\n// y.rs: "two"\n'
        self.assertEqual(len(check.stale_quotes("a.rs", text, sources)), 2)
        self.assertEqual(len(check.stale_quotes("a.rs", text, sources, {"y.rs"})), 1)


class Scope(unittest.TestCase):
    def test_source_files_in_the_checked_folders(self):
        self.assertTrue(check.in_scope("crates/core/src/db.rs"))
        self.assertTrue(check.in_scope("apps/desktop/src/lib/App.svelte"))
        self.assertTrue(check.in_scope("tests/e2e/run.mjs"))
        self.assertTrue(check.in_scope("scripts/release.py"))
        self.assertTrue(check.in_scope(".githooks/pre-commit"))
        self.assertTrue(check.in_scope(".github/workflows/check.yml"))
        self.assertTrue(check.in_scope("apps/desktop/src/A.tsx"))
        self.assertFalse(check.in_scope("scripts/citations-check.py"))
        self.assertFalse(check.in_scope("scripts/README.md"))
        self.assertFalse(check.in_scope("apps/desktop/node_modules/x/index.js"))
        self.assertFalse(check.in_scope("crates/core/tests/data/vectors.json"))


class Main(unittest.TestCase):
    """The check run as a command, on a small repository of its own."""

    BAD, GOOD = "// as TODO.md has it\n", "// as db.rs has it\n"
    SAID = "names a document this repository doesn't have: 'TODO.md'"

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        # A git hook's own variables would name the repository it runs in.
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        for patched in (
            mock.patch.object(check, "ROOT", self.root),
            mock.patch.object(check, "ALLOW_FILE", self.root / "scripts/citations-allow.txt"),
            mock.patch.dict(os.environ, env, clear=True),
        ):
            patched.start()
            self.addCleanup(patched.stop)
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)

    def write(self, path: str, text: str):
        """`path` holds `text`, and is tracked, staged so."""
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text, encoding="utf-8")
        # (Forced: the computer's own ignored files are none of this repository's.)
        subprocess.run(["git", "add", "--force", path], cwd=self.root, check=True)

    def run_on(self, *args: str) -> tuple[int, list[str]]:
        """What it exits with, given `args`, and the lines it prints."""
        said = io.StringIO()
        with mock.patch("sys.argv", ["citations-check.py", *args]), contextlib.redirect_stdout(said):
            with self.assertRaises(SystemExit) as ended:
                check.main()
        return ended.exception.code, said.getvalue().splitlines()

    def test_every_tracked_source_file_is_read(self):
        self.write("tests/a.mjs", self.GOOD)
        self.write("crates/a.rs", "// x (citations: allow a quote)\n")
        self.write("docs/a.mjs", self.BAD)
        (self.root / "tests/untracked.mjs").write_text(self.BAD)
        self.assertEqual(self.run_on(), (0, ["1 allow marker"]))
        self.write("apps/a.ts", self.BAD)
        self.write("tests/a.mjs", self.GOOD + self.BAD)
        lines = [f"apps/a.ts:1: {self.SAID}", f"tests/a.mjs:2: {self.SAID}"]
        self.assertEqual(self.run_on(), (1, [*lines, "1 allow marker"]))
        # A document of the repository's own may be named.
        self.write("TODO.md", "")
        self.assertEqual(self.run_on(), (0, ["1 allow marker"]))

    def test_only_the_files_named_are_read(self):
        self.write("tests/a.mjs", self.BAD)
        self.write("tests/b.mjs", self.GOOD)
        self.assertEqual(self.run_on(str(self.root / "tests/b.mjs")), (0, ["0 allow markers"]))
        self.assertEqual(self.run_on(str(self.root / "tests/a.mjs"))[0], 1)

    def test_staged_files_are_read_as_staged(self):
        self.write("tests/a.mjs", self.BAD)
        self.write("tests/b.mjs", self.GOOD)
        # Each changed since it was staged.
        (self.root / "tests/a.mjs").write_text(self.GOOD)
        (self.root / "tests/b.mjs").write_text(self.BAD)
        self.assertEqual(self.run_on("--staged"), (1, [f"tests/a.mjs:1: {self.SAID}", "0 allow markers"]))

    def test_a_listed_file_is_left_out_till_it_is_clean(self):
        self.write("scripts/citations-allow.txt", "# Not yet rewritten.\ntests/a.mjs\n")
        self.write("tests/a.mjs", self.BAD)
        self.write("tests/b.mjs", self.BAD)
        self.assertEqual(self.run_on(), (1, [f"tests/b.mjs:1: {self.SAID}", "0 allow markers"]))
        self.write("tests/b.mjs", self.GOOD)
        self.assertEqual(self.run_on(), (0, ["0 allow markers"]))
        self.write("tests/a.mjs", self.GOOD)
        off = "tests/a.mjs: nothing left to refuse: take it off scripts/citations-allow.txt"
        self.assertEqual(self.run_on(), (1, [off, "0 allow markers"]))
        self.write("scripts/citations-allow.txt", "tests/gone.mjs\n")
        gone = "scripts/citations-allow.txt: tests/gone.mjs isn't a source file here"
        self.assertEqual(self.run_on(), (1, [gone, "0 allow markers"]))


if __name__ == "__main__":
    unittest.main()
