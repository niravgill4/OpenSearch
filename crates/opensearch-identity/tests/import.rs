use std::fs;
use std::path::{Path, PathBuf};

use opensearch_identity::bookmarks::{Bookmark, BookmarkStore};
use opensearch_identity::import::*;
use proptest::prelude::*;
use rusqlite::Connection;
use tempfile::TempDir;

fn write(dir: &TempDir, name: &str, content: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, content).unwrap();
    path
}

fn database(path: &Path, sql: &str) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(sql).unwrap();
    db
}

fn names(folder: &[&str]) -> Vec<String> {
    folder.iter().map(|s| s.to_string()).collect()
}

const CHROMIUM_HISTORY: &str = "
    CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT,
        visit_count INTEGER, last_visit_time INTEGER, hidden INTEGER DEFAULT 0);
    INSERT INTO urls(url,title,visit_count,last_visit_time) VALUES
        ('https://a.com/', 'A', 3, 13344473600000000),
        ('chrome://settings', 'S', 1, 13344473600000000),
        ('https://b.com/', NULL, 1, 13344473700000000);
    INSERT INTO urls(url,title,visit_count,last_visit_time,hidden)
        VALUES ('https://hidden.com/', 'h', 1, 1, 1);";

const FIREFOX: &str = "
    CREATE TABLE moz_places(id INTEGER PRIMARY KEY, url TEXT, title TEXT,
        visit_count INTEGER, hidden INTEGER DEFAULT 0, last_visit_date INTEGER);
    CREATE TABLE moz_bookmarks(id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER,
        parent INTEGER, title TEXT, dateAdded INTEGER, guid TEXT);
    INSERT INTO moz_places VALUES
        (1, 'https://a.com/', 'A page', 2, 0, 1700000000000000),
        (2, 'place:sort=8', 'smart', 0, 0, NULL);
    INSERT INTO moz_bookmarks VALUES
        (1, 2, NULL, 0, '', 0, 'root________'),
        (2, 2, NULL, 1, 'toolbar', 0, 'toolbar_____'),
        (3, 2, NULL, 1, 'tags', 0, 'tags________'),
        (4, 2, NULL, 2, 'Work', 0, 'aaaaaaaaaaaa'),
        (5, 1, 1, 4, 'My A', 1600000000000000, 'bbbbbbbbbbbb'),
        (6, 2, NULL, 3, 'rust', 0, 'cccccccccccc'),
        (7, 1, 1, 6, NULL, 0, 'dddddddddddd'),
        (8, 1, 2, 2, 'Smart', 0, 'eeeeeeeeeeee'),
        (9, 2, NULL, 10, 'loop', 0, 'ffffffffffff'),
        (10, 2, NULL, 9, 'loop', 0, 'gggggggggggg'),
        (11, 1, 1, 9, 'In a cycle', 0, 'hhhhhhhhhhhh');";

#[test]
fn netscape_bookmarks() {
    let dir = TempDir::new().unwrap();
    let path = write(
        &dir,
        "export.html",
        r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE><H1>Bookmarks Menu</H1>
<DL><p>
    <DT><H3 ADD_DATE="1">Toolbar &amp; more</H3>
    <DL><p>
        <DT><A HREF="https://a.com/?x=1&amp;y=>2" ADD_DATE="1700000000" TAGS="one,two">A &lt;b&gt; é</A>
        <dt><a href='https://b.com'>B</a>
    </DL><p>
    <DT><A HREF="https://c.com/">C</A>
    <DT><A HREF="javascript:alert(1)">bad</A>
</DL>"#,
    );
    assert_eq!(detect(&path), Ok(SourceKind::NetscapeBookmarks));
    let found = read_bookmarks(&path).unwrap();
    assert_eq!(found[0].url, "https://a.com/?x=1&y=>2");
    assert_eq!(found[0].title, "A <b> é");
    assert_eq!(found[0].folder, names(&["Toolbar & more"]));
    assert_eq!(found[0].tags, names(&["one", "two"]));
    assert_eq!(found[0].added, 1_700_000_000);
    assert_eq!(found[1].url, "https://b.com");
    assert!(found[2].folder.is_empty());

    let mut store = BookmarkStore::default();
    assert_eq!(
        store.import(found.clone()),
        3,
        "the script bookmark is refused"
    );
    assert_eq!(store.import(found), 0);
}

#[test]
fn export_round_trips_and_escapes() {
    let mut store = BookmarkStore::default();
    let nasty = Bookmark {
        url: "https://a.com/?q=\"><script>".into(),
        title: "</A><script>x</script>".into(),
        folder: names(&["</H3>", "inner"]),
        tags: names(&["t\"1", "a,b"]),
        added: 7,
        ..Bookmark::default()
    };
    store.add(nasty).unwrap();
    store
        .add(Bookmark {
            url: "https://b.com".into(),
            ..Bookmark::default()
        })
        .unwrap();
    let html = store.export_netscape();
    assert!(!html.contains("<script>"));

    let dir = TempDir::new().unwrap();
    let back = read_bookmarks(&write(&dir, "out.html", &html)).unwrap();
    let mut again = BookmarkStore::default();
    assert_eq!(again.import(back), 2);
    for original in &store.bookmarks {
        let copy = again
            .bookmarks
            .iter()
            .find(|b| b.url == original.url)
            .unwrap();
        assert_eq!(
            (&copy.title, &copy.folder, &copy.tags, copy.added),
            (
                &original.title,
                &original.folder,
                &original.tags,
                original.added
            )
        );
    }
}

#[test]
fn bookmark_store_operations() {
    let mut store = BookmarkStore::default();
    for bad in [
        "javascript:alert(1)",
        " JavaScript:x",
        "data:text/html,x",
        "nonsense",
    ] {
        let bookmark = Bookmark {
            url: bad.into(),
            ..Bookmark::default()
        };
        assert!(store.add(bookmark).is_err(), "{bad}");
    }
    let id = store
        .add(Bookmark {
            url: "https://docs.rs".into(),
            title: "Rust docs".into(),
            folder: names(&["dev", "rust"]),
            tags: names(&["ref", "ref", " "]),
            ..Bookmark::default()
        })
        .unwrap();
    assert_eq!(store.bookmarks[0].tags, names(&["ref"]));
    assert_eq!(store.search("rust REF").len(), 1);
    assert_eq!(store.search("rust python").len(), 0);
    assert_eq!(store.folders(), [names(&["dev"]), names(&["dev", "rust"])]);
    let mut moved = store.bookmarks[0].clone();
    moved.folder.clear();
    store.update(moved).unwrap();
    assert_eq!(store.in_folder(&[]).len(), 1);
    assert!(store.remove(&id));
    assert!(!store.remove(&id));
}

#[test]
fn chromium_bookmarks() {
    let dir = TempDir::new().unwrap();
    let path = write(
        &dir,
        "Bookmarks",
        r#"{"checksum":"x","roots":{"bookmark_bar":{"name":"Bookmarks bar","type":"folder","children":[
            {"type":"url","name":"A","url":"https://a.com/","date_added":"13344473600000000"},
            {"type":"folder","name":"Sub","children":[{"type":"url","name":"B","url":"https://b.com/"}]}
        ]}},"version":1}"#,
    );
    let found = read_bookmarks(&path).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].added, 1_700_000_000);
    assert_eq!(found[1].folder, names(&["Bookmarks bar", "Sub"]));
}

#[test]
fn chromium_history_from_a_database_in_use() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("History");
    // An open writer in WAL mode: the newest rows live only in the -wal file.
    let db = database(
        &path,
        "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;",
    );
    db.execute_batch(CHROMIUM_HISTORY).unwrap();
    db.execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN IMMEDIATE;")
        .unwrap();
    let history = read_history(&path).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].url, "https://b.com/");
    assert_eq!(history[0].title, "");
    assert_eq!(history[1].visits, 3);
    assert_eq!(history[1].last_visit, 1_700_000_000);
    assert!(read_bookmarks(&path).is_err());
}

#[test]
fn firefox_bookmarks_tags_and_history() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("places.sqlite");
    drop(database(&path, FIREFOX));
    let before = fs::read(&path).unwrap();
    assert_eq!(detect(&path), Ok(SourceKind::FirefoxPlaces));

    let found = read_bookmarks(&path).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].title, "My A");
    assert_eq!(found[0].folder, names(&["Bookmarks Toolbar", "Work"]));
    assert_eq!(found[0].tags, names(&["rust"]));
    assert_eq!(found[0].added, 1_600_000_000);
    assert!(found[1].folder.len() <= 32, "a parent cycle ends");

    let history = read_history(&path).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].last_visit, 1_700_000_000);
    assert_eq!(
        fs::read(&path).unwrap(),
        before,
        "the original is untouched"
    );
}

#[test]
fn hostile_databases_are_errors() {
    let dir = TempDir::new().unwrap();
    let view = dir.path().join("view");
    drop(database(
        &view,
        "CREATE VIEW urls AS WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x FROM r)
         SELECT x AS url, x AS title, x AS visit_count, x AS last_visit_time, 0 AS hidden FROM r;",
    ));
    assert!(read_history(&view).is_err());
    let columns = dir.path().join("columns");
    drop(database(&columns, "CREATE TABLE urls(junk)"));
    assert!(read_history(&columns).is_err());
    let garbage = write(&dir, "garbage", "SQLite format 3\0 but not really");
    assert!(read_history(&garbage).is_err());
    assert!(read_history(dir.path()).is_err());
    assert!(read_history(&dir.path().join("missing")).is_err());
    #[cfg(unix)]
    assert!(read_bookmarks(Path::new("/dev/zero")).is_err());
}

#[test]
fn password_exports() {
    let cases = [
        (
            CsvFormat::Chromium,
            "name,url,username,password,note\nA,https://a.com/,ann,\"p,w\"\"d\",hi\n",
        ),
        (
            CsvFormat::Firefox,
            "\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\"\n\
             \"https://a.com/\",\"ann\",\"p,w\"\"d\",,\"\",\"{x}\",\"1700000000000\"\n",
        ),
        (
            CsvFormat::Bitwarden,
            "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n\
             ,,login,A,hi,,0,\"https://a.com/,https://b.com\",ann,\"p,w\"\"d\",GEZDGNBV\n\
             ,,note,N,secret,,0,,,,\n",
        ),
        (
            CsvFormat::OnePassword,
            "\u{feff}Title,Url,Username,Password,OTPAuth,Favorite,Archived,Tags,Notes\n\
             A,https://a.com/,ann,\"p,w\"\"d\",,,,,hi\n",
        ),
    ];
    let dir = TempDir::new().unwrap();
    for (format, csv) in cases {
        let path = write(&dir, "passwords.csv", csv);
        assert_eq!(detect(&path), Ok(SourceKind::PasswordCsv(format)));
        let import = read_passwords_csv(&path).unwrap();
        assert_eq!(import.format, format);
        assert_eq!(import.logins.len(), 1, "{format:?}");
        let login = &import.logins[0];
        assert_eq!(login.site, "https://a.com/");
        assert_eq!(login.username, "ann");
        assert_eq!(login.password.expose(), "p,w\"d");
        assert_eq!(import.skipped, usize::from(format == CsvFormat::Bitwarden));
        match format {
            CsvFormat::Firefox => assert_eq!(login.created, 1_700_000_000),
            CsvFormat::Bitwarden => assert_eq!(login.totp.as_ref().unwrap().expose(), "GEZDGNBV"),
            _ => assert_eq!(login.notes.expose(), "hi"),
        }
        assert!(!format!("{import:?}").contains("p,w"));
    }
    assert!(parse_password_csv("a,b,c\n1,2,3\n").is_err());
    assert!(parse_password_csv("").is_err());
}

#[test]
fn finds_profiles_of_each_browser() {
    let home = TempDir::new().unwrap();
    for file in [
        "AppData/Local/Google/Chrome/User Data/Default/Bookmarks",
        "AppData/Local/Google/Chrome/User Data/Profile 1/History",
        "AppData/Local/Google/Chrome/User Data/System Profile/History",
        ".config/BraveSoftware/Brave-Browser/Default/History",
        "Library/Application Support/Microsoft Edge/Default/Bookmarks",
        ".config/vivaldi/Default/Bookmarks",
        ".mozilla/firefox/abcd.default/places.sqlite",
        "AppData/Roaming/Mozilla/Firefox/Profiles/x.release/places.sqlite",
        ".mozilla/firefox/Crash Reports/nothing",
    ] {
        let path = home.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    let found = find_profiles(&[home.path().to_path_buf(), home.path().join("nobody")]);
    let summary: Vec<(Browser, &str)> =
        found.iter().map(|p| (p.browser, p.name.as_str())).collect();
    assert_eq!(
        summary,
        [
            (Browser::Chrome, "Default"),
            (Browser::Chrome, "Profile 1"),
            (Browser::Edge, "Default"),
            (Browser::Brave, "Default"),
            (Browser::Vivaldi, "Default"),
            (Browser::Firefox, "x.release"),
            (Browser::Firefox, "abcd.default"),
        ]
    );
    assert!(found[0].bookmarks.is_some() && found[0].history.is_none());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn parsers_never_panic(
        body in "(<|>|/|\"|'|=| |a|A|dl|DL|h3|href|tags|&|#|;|é|,|\n|\\{|\\}|.){0,200}"
    ) {
        let dir = TempDir::new().unwrap();
        for head in ["<!DOCTYPE NETSCAPE-Bookmark-file-1>", "{\"roots\":", "url,username,password\n", ""] {
            let path = write(&dir, "f", &format!("{head}{body}"));
            let _ = read_bookmarks(&path);
            let _ = read_history(&path);
            let _ = read_passwords_csv(&path);
        }
        let _ = parse_password_csv(&body);
    }
}
