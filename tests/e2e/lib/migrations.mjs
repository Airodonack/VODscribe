// The library's migrations, read out of crates/core/src/db.rs (this
// version's, or an older release's from git): what the upgrade scenarios
// count, and what makes an older release's library (fixtures/).

/** The names of the migrations in db.rs's text `source`, in the order `Db::open` runs them. */
export function migrationNames(source) {
  // A list in open_inner until 0.7.4's development, the constant MIGRATIONS since.
  const list = source.match(/(?:let migrations = \[|const MIGRATIONS: &\[&str\] = &\[)([\s\S]*?)\];/);
  if (!list) throw new Error("db.rs has no list of migrations");
  return list[1]
    .replace(/\/\/.*$/gm, "")
    .split(",")
    .map((name) => name.trim())
    .filter(Boolean);
}

/**
 * The migrations' SQL, in order. Throws for one that isn't a string of SQL
 * to run: a name that isn't a string constant, or a step done in Rust, its
 * SQL only a comment. A library made without it would be one no release had.
 */
export function migrationSql(source) {
  const constants = new Map();
  for (const [, name, raw, plain] of source.matchAll(/^const (\w+): &str =\s*(?:r#"([\s\S]*?)"#|"([\s\S]*?)");$/gm))
    constants.set(name, raw ?? plain);
  return migrationNames(source).map((name) => {
    const sql = constants.get(name);
    if (sql === undefined) throw new Error(`${name} isn't a string constant`);
    if (!sql.replace(/--.*$/gm, "").trim()) throw new Error(`${name} is done in Rust, not in SQL: ${sql.trim()}`);
    return sql;
  });
}
