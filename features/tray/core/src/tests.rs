use super::*;
use crate::test_items::{FakeProcess, FakeUnit, Item, LookItem, Menu, MenuNode, MenuOnlyItem, register, serve_item};
use nova_hub::{ClientQueue, Outgoing};
use nova_session_bus::TestBus;
use nova_test_support::{TempDir, eventually, wait_until};
use serde_json::{Value, json};
use std::os::unix::net::UnixStream;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;

const WAIT: Duration = Duration::from_secs(4 * CALL_TIMEOUT.as_secs());

static RED_DOT: std::sync::LazyLock<look::Pixmap> = std::sync::LazyLock::new(|| (1, 1, vec![255, 255, 0, 0]));

struct Fixture {
    dir: TempDir,
    bus: TestBus,
    hub: Arc<Hub>,
    logger: Arc<Logger>,
    ui: Receiver<Outgoing>,
    _ui_stream: UnixStream,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = nova_test_support::TempDir::new(&format!("tray-{name}"));
        std::fs::create_dir_all(dir.join("proc")).unwrap();
        let bus = TestBus::start(&dir.join("bus"));
        let hub = Arc::new(Hub::default());
        let logger = Arc::new(Logger::open(&dir.join("logs"), LogLevel::Debug, false, Arc::clone(&hub)).unwrap());
        let (ui_stream, other_end) = UnixStream::pair().unwrap();
        let (queue, ui) = ClientQueue::new(&other_end).unwrap();
        let id = hub.register(queue);
        hub.subscribe(id, nova_tray_api::TOPIC);
        Self { dir, bus, hub, logger, ui, _ui_stream: ui_stream }
    }

    fn tray(&self, apps: Option<Arc<AppIndex>>) -> Arc<Tray> {
        let sources = Sources {
            bus: Bus::Address(self.bus.address.clone()),
            state_file: self.dir.join("tray.json"),
            proc_root: self.dir.join("proc"),
            cgroup_root: self.dir.join("cgroup"),
            icons: Arc::new(Icons::new(nova_icons::HICOLOR.into(), &[self.dir.join("share")], None)),
            pictures: self.dir.join("pictures"),
        };
        let apps = apps.unwrap_or_else(|| AppIndex::of(None, &self.logger));
        Tray::start(sources, apps, Arc::clone(&self.hub), Arc::clone(&self.logger))
    }

    fn connect(&self) -> Connection {
        self.bus.connect()
    }

    fn next_items(&self) -> Value {
        nova_hub::next_named(&self.ui, "tray", WAIT)["items"].clone()
    }

    fn run_in_unit(&self, unit: &str) {
        let process = self.dir.join("proc").join(std::process::id().to_string());
        std::fs::create_dir_all(&process).unwrap();
        std::fs::write(process.join("cgroup"), format!("0::/user.slice/app.slice/{unit}\n")).unwrap();
    }

    fn apps(&self, entries: &[(&str, &str)]) -> Arc<AppIndex> {
        let folder = self.dir.join("share/applications");
        std::fs::create_dir_all(&folder).unwrap();
        for (id, keys) in entries {
            std::fs::write(folder.join(id), format!("[Desktop Entry]\nType=Application\n{keys}\n")).unwrap();
        }
        let apps = AppIndex::of(Some(&self.dir.join("share")), &self.logger);
        wait_until(WAIT, "the index to read the entries", || apps.read().scanned());
        apps
    }
}

fn put_up(fixture: &Fixture, name: Option<&str>, path: &str, service: &str, id: &str) -> Connection {
    put_up_item(fixture, name, path, service, item(id, Arc::default()))
}

fn put_up_item(fixture: &Fixture, name: Option<&str>, path: &str, service: &str, item: Item) -> Connection {
    let connection = fixture.connect();
    serve_item(&connection, name, path, service, item);
    connection
}

fn item(id: &str, activated: Arc<std::sync::atomic::AtomicUsize>) -> Item {
    Item { id: id.into(), title: format!("{id} title"), activated }
}

fn watcher_property<T: TryFrom<OwnedVariant>>(connection: &Connection, name: &str) -> T
where
    T::Error: std::fmt::Debug,
{
    zbus::block_on(async {
        let reply = connection
            .call_method(Some(WATCHER_NAME), WATCHER_PATH, Some(PROPERTIES), "Get", &(WATCHER_NAME, name))
            .await
            .unwrap();
        reply.body().deserialize::<OwnedVariant>().unwrap().try_into().unwrap()
    })
}

#[test]
fn an_electron_item_shows_with_its_app_and_goes_with_it() {
    let fixture = Fixture::new("electron");
    let apps = fixture.dir.join("share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("discord.desktop"), "[Desktop Entry]\nType=Application\nName=Discord\nExec=true\n")
        .unwrap();
    let apps = AppIndex::of(Some(&fixture.dir.join("share")), &fixture.logger);
    wait_until(WAIT, "the index to find discord.desktop", || apps.find_app(&["discord".into()]).is_some());
    fixture.run_in_unit("app-discord-375306.scope");
    let tray = fixture.tray(Some(Arc::clone(&apps)));

    let activated = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let item_id = "chrome_status_icon_1";
    let app =
        put_up_item(&fixture, None, "/StatusNotifierItem", "/StatusNotifierItem", item(item_id, activated.clone()));
    let address = format!("{}/StatusNotifierItem", app.unique_name().unwrap());
    let items = fixture.next_items();
    assert_eq!(items[0]["address"], json!(address));
    assert_eq!(items[0]["id"], "chrome_status_icon_1");
    assert_eq!(items[0]["title"], "chrome_status_icon_1 title");
    assert_eq!(items[0]["app"]["id"], "discord.desktop");
    let host = fixture.connect();
    assert_eq!(watcher_property::<Vec<String>>(&host, "RegisteredStatusNotifierItems"), std::slice::from_ref(&address));

    assert_eq!(tray.activate_app("discord.desktop"), Ok(true));
    assert_eq!(activated.load(Ordering::SeqCst), 1);
    assert_eq!(tray.activate_app("steam.desktop"), Ok(false));

    drop(app);
    assert_eq!(fixture.next_items(), json!([]));
    assert!(watcher_property::<Vec<String>>(&host, "RegisteredStatusNotifierItems").is_empty());
    tray.stop();
    apps.forget();
}

#[test]
fn an_item_started_from_a_terminal_is_not_the_terminal_s() {
    let fixture = Fixture::new("from-a-terminal");
    let apps = fixture.apps(&[
        ("kitty.desktop", "Name=kitty\nExec=kitty\nCategories=System;TerminalEmulator;"),
        ("nm-applet.desktop", "Name=NetworkManager Applet\nExec=nm-applet\nNoDisplay=true"),
    ]);
    let own = std::process::id();
    let kitty = own + 1;
    let shell = own + 2;
    let scope = format!("app-kitty-{kitty}.scope");
    let unit = FakeUnit { proc: &fixture.dir.join("proc"), cgroups: &fixture.dir.join("cgroup"), name: &scope };
    unit.holds(&[
        FakeProcess { pid: own, comm: "nm-applet", cmdline: "nm-applet", session: shell, started: 900 },
        FakeProcess { pid: kitty, comm: "kitty", cmdline: "kitty", session: kitty, started: 100 },
    ]);
    let tray = fixture.tray(Some(Arc::clone(&apps)));

    let _app = put_up(&fixture, None, DEFAULT_ITEM_PATH, DEFAULT_ITEM_PATH, "nm-applet");
    let items = fixture.next_items();
    assert_eq!(items[0]["id"], "nm-applet");
    assert_eq!(items[0]["title"], "nm-applet title");
    assert!(items[0].get("app").is_none(), "{items}");
    assert!(!tray.has_app("kitty.desktop"), "opening the terminal doesn't click the applet");
    tray.stop();
    apps.forget();
}

#[test]
fn apps_that_start_themselves_keep_their_names() {
    let fixture = Fixture::new("own-names");
    let apps = fixture.apps(&[
        ("vesktop.desktop", "Name=Discord\nExec=vesktop %U\nStartupWMClass=Vesktop"),
        ("ferdium.desktop", "Name=Ferdium\nExec=ferdium %U\nStartupWMClass=ferdium"),
        ("ferdium-linear.desktop", "Name=Linear\nExec=/nix/store/gs3a/bin/ferdium-open-service 89d24d62"),
        (
            "com.superwhisper.Superwhisper.desktop",
            "Name=Superwhisper\nExec=superwhisper settings --window\nStartupWMClass=com.superwhisper.Superwhisper",
        ),
        (
            "superwhisper-url.desktop",
            "Name=Superwhisper License Activation\nExec=superwhisper open-url\nNoDisplay=true",
        ),
    ]);
    let electron = "/nix/store/d5f4/libexec/electron/electron --start-minimized /nix/store/7rh4/resources/app.asar";
    let ferdium = "/nix/store/f0rh/opt/Ferdium/.ferdium-wrapped --ozone-platform-hint=auto --enable-wayland-ime=true";
    let indicator = "/nix/store/2bka/share/superwhisper/app/bin/superwhisper-indicator";
    let icon = "/run/user/1000/superwhisper-tray-6367-0/IconReady-ready-dark-1.svg";
    let (proc, cgroups) = (fixture.dir.join("proc"), fixture.dir.join("cgroup"));
    for (unit, (comm, cmdline), (id, icon_name), app) in [
        ("app-vesktop-6072.scope", ("electron", electron), ("vesktop_status_icon_1", ""), "vesktop.desktop"),
        ("app-ferdium-6059.scope", (".ferdium-wrappe", ferdium), ("ferdium", "ferdium-tray-15"), "ferdium.desktop"),
        (
            "superwhisper.service",
            ("superwhisper-in", indicator),
            ("superwhisper", icon),
            "com.superwhisper.Superwhisper.desktop",
        ),
    ] {
        let process = FakeProcess { pid: 6000, comm, cmdline, session: 6000, started: 1 };
        FakeUnit { proc: &proc, cgroups: &cgroups, name: unit }.holds(&[process]);
        let names = app::item_names(&app::Roots { proc: &proc, cgroups: &cgroups }, Some(6000), id, icon_name);
        assert_eq!(apps.find_app(&names).map(|found| found.id).as_deref(), Some(app), "{names:?}");
    }
    apps.forget();
}

#[test]
fn a_bus_name_item_gets_the_default_path() {
    let fixture = Fixture::new("bus-name");
    let _tray = fixture.tray(None);
    let name = "org.kde.StatusNotifierItem-4242-1";
    let _app = put_up(&fixture, Some(name), "/StatusNotifierItem", name, "steam");
    let items = fixture.next_items();
    assert_eq!(items[0]["address"], json!(format!("{name}/StatusNotifierItem")));
    assert_eq!(items[0]["id"], "steam");
    assert!(items[0].get("app").is_none());
}

#[test]
fn a_host_is_always_there_and_bad_registrations_are_refused() {
    let fixture = Fixture::new("refused");
    let _tray = fixture.tray(None);
    let app = fixture.connect();
    assert!(watcher_property::<bool>(&app, "IsStatusNotifierHostRegistered"));
    for service in ["not a name", "org.nobody.Owns.This", "/bad//path", &"a".repeat(MAX_SERVICE_LEN + 1)] {
        assert!(zbus::block_on(register(&app, service)).is_err(), "{service} is refused");
    }
    assert!(watcher_property::<Vec<String>>(&app, "RegisteredStatusNotifierItems").is_empty());
}

#[test]
fn nothing_takes_the_name_and_a_queued_tray_takes_over_when_the_first_stops() {
    let fixture = Fixture::new("queued");
    let first = fixture.tray(None);
    let other = fixture.connect();
    let replacing =
        zbus::block_on(other.request_name_with_flags(WATCHER_NAME, zbus::fdo::RequestNameFlags::REPLACE_EXISTING));
    assert_eq!(replacing.unwrap(), RequestNameReply::InQueue, "the running tray keeps the name");
    drop(other);
    let second = fixture.tray(None);
    first.stop();
    let app = eventually(WAIT, "the second tray to take over", || put_up_retrying(&fixture));
    assert_eq!(fixture.next_items()[0]["id"], "late");
    drop(app);
    second.stop();
}

fn put_up_retrying(fixture: &Fixture) -> Option<Connection> {
    let connection = fixture.connect();
    zbus::block_on(async {
        let item = Item { id: "late".into(), title: String::new(), activated: Arc::default() };
        connection.object_server().at("/StatusNotifierItem", item).await.unwrap();
        register(&connection, "/StatusNotifierItem").await.ok()?;
        Some(())
    })?;
    Some(connection)
}

#[test]
fn hidden_apps_are_remembered_across_restarts() {
    let fixture = Fixture::new("hidden");
    let tray = fixture.tray(None);
    assert!(tray.hide("steam", true).is_err(), "only an app in the tray can be hidden");
    let _app = put_up(&fixture, None, "/StatusNotifierItem", "/StatusNotifierItem", "steam");
    fixture.next_items();
    tray.hide("steam", true).unwrap();
    let event = |fixture: &Fixture| loop {
        if let Outgoing::Line(line) = fixture.ui.recv_timeout(WAIT).expect("a tray event") {
            let event: Value = serde_json::from_str(&line).unwrap();
            if event["event"] == "tray" {
                return event["data"].clone();
            }
        }
    };
    assert_eq!(event(&fixture)["hidden"], json!(["steam"]));
    tray.stop();

    let tray = fixture.tray(None);
    tray.hide("steam", false).unwrap();
    assert!(event(&fixture).get("hidden").is_none());
    tray.stop();
}

#[test]
fn an_item_with_only_a_menu_is_never_activated() {
    let fixture = Fixture::new("menu-only");
    let apps = fixture.dir.join("share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("spotify.desktop"), "[Desktop Entry]\nType=Application\nName=Spotify\nExec=true\n")
        .unwrap();
    let apps = AppIndex::of(Some(&fixture.dir.join("share")), &fixture.logger);
    wait_until(WAIT, "the index to find spotify.desktop", || apps.find_app(&["spotify".into()]).is_some());
    fixture.run_in_unit("app-spotify-277486.scope");
    let tray = fixture.tray(Some(apps));

    let path = "/org/ayatana/NotificationItem/spotify_client";
    let app = fixture.connect();
    serve_item(&app, None, path, path, MenuOnlyItem { id: "spotify-client".into(), title: "spotify".into() });
    let items = fixture.next_items();
    assert_eq!(items[0]["app"]["id"], "spotify.desktop", "{items}");
    assert_eq!(items[0]["menu_only"], true, "introspected, it has no Activate");

    assert!(tray.has_app("spotify.desktop"), "it runs, in the tray");
    assert_eq!(tray.activate_app("spotify.desktop"), Ok(false), "its icon can't show its window");
    let address = items[0]["address"].as_str().unwrap();
    let click = tray.activate(address).unwrap_err();
    assert!(click.contains("only a menu"), "{click}");
    tray.stop();
}

#[test]
fn introspection_says_which_methods_an_interface_has() {
    let ayatana = r#"<node>
  <interface name="org.freedesktop.DBus.Properties"><method name="Get"></method></interface>
  <interface name="org.kde.StatusNotifierItem">
    <method name="Scroll"><arg type="i" name="delta" direction="in"/></method>
    <method name="SecondaryActivate"><arg type="i" name="x" direction="in"/></method>
    <method name="XAyatanaSecondaryActivate"><arg type="u" name="timestamp" direction="in"/></method>
  </interface>
</node>"#;
    assert_eq!(has_method(ayatana, ITEM_INTERFACE, "Activate"), Some(false));
    assert_eq!(has_method(ayatana, ITEM_INTERFACE, "Scroll"), Some(true));
    let kde = "<node><interface name='org.kde.StatusNotifierItem'><method name='Activate'/></interface></node>";
    assert_eq!(has_method(kde, ITEM_INTERFACE, "Activate"), Some(true));
    let other = r#"<node><interface name="org.freedesktop.DBus.Peer"><method name="Activate"/></interface></node>"#;
    assert_eq!(has_method(other, ITEM_INTERFACE, "Activate"), None, "another interface's method isn't the item's");
}

#[test]
fn an_app_with_its_own_item_loses_its_bridged_x11_one() {
    let item = |id: &str, app: Option<&str>| TrayItem {
        address: format!(":1.{id}/StatusNotifierItem"),
        id: id.into(),
        title: id.into(),
        app: app.map(|app| App { id: app.into(), name: app.into(), description: None, icon: None }),
        menu_only: false,
        icon: None,
        attention: false,
        has_menu: false,
        is_menu: false,
    };
    let items = vec![
        (false, item("steam", Some("steam.desktop"))),
        (true, item("steam", Some("steam.desktop"))),
        (true, item("wine-app", None)),
        (true, item("xterm", Some("xterm.desktop"))),
    ];
    let ids: Vec<String> = without_bridged_twins(items).into_iter().map(|item| item.address).collect();
    assert_eq!(ids, [":1.steam/StatusNotifierItem", ":1.wine-app/StatusNotifierItem", ":1.xterm/StatusNotifierItem"]);
}

struct OtherApp(std::process::Child);

impl OtherApp {
    const NAME: &str = "org.example.OtherApp";

    fn start(fixture: &Fixture) -> Self {
        let child = std::process::Command::new("dbus-test-tool")
            .args(["echo", &format!("--name={}", Self::NAME)])
            .env("DBUS_SESSION_BUS_ADDRESS", &fixture.bus.address)
            .spawn()
            .unwrap();
        let other = Self(child);
        let connection = fixture.connect();
        wait_until(WAIT, "the other app to take its name", || {
            zbus::block_on(name_owner(&connection, Self::NAME)).is_ok()
        });
        other
    }
}

impl Drop for OtherApp {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn an_app_registers_only_items_in_its_own_process() {
    let fixture = Fixture::new("not-own");
    let _tray = fixture.tray(None);
    let _other = OtherApp::start(&fixture);
    let app = fixture.connect();
    let other_unique = zbus::block_on(name_owner(&app, OtherApp::NAME)).unwrap();
    for service in [OtherApp::NAME.to_string(), format!("{other_unique}/StatusNotifierItem"), other_unique.clone()] {
        assert!(zbus::block_on(register(&app, &service)).is_err(), "{service} is refused");
    }
    assert!(watcher_property::<Vec<String>>(&app, "RegisteredStatusNotifierItems").is_empty());
}

#[test]
fn an_app_registers_an_item_on_another_of_its_connections() {
    let fixture = Fixture::new("own-other-connection");
    let _tray = fixture.tray(None);
    let item_connection = fixture.connect();
    zbus::block_on(item_connection.object_server().at(DEFAULT_ITEM_PATH, item("wine-app", Arc::default()))).unwrap();
    let item_bus = item_connection.unique_name().unwrap().to_string();
    let app = fixture.connect();
    zbus::block_on(register(&app, &item_bus)).unwrap();
    let items = fixture.next_items();
    assert_eq!(items[0]["address"], json!(format!("{item_bus}{DEFAULT_ITEM_PATH}")));
    assert_eq!(items[0]["id"], "wine-app");
    drop(item_connection);
    wait_until(WAIT, "the item to go with its connection", || {
        watcher_property::<Vec<String>>(&app, "RegisteredStatusNotifierItems").is_empty()
    });
}

#[test]
fn an_item_that_cant_tell_its_id_is_dropped() {
    let fixture = Fixture::new("no-id");
    let _tray = fixture.tray(None);
    let app = fixture.connect();
    let other = Item { id: "other".into(), title: String::new(), activated: Arc::default() };
    zbus::block_on(app.object_server().at("/Other", other)).unwrap();
    zbus::block_on(register(&app, "/Nothing")).unwrap();
    wait_until(WAIT, "the item without an id to be dropped", || {
        watcher_property::<Vec<String>>(&app, "RegisteredStatusNotifierItems").is_empty()
    });
    let real = put_up(&fixture, None, "/StatusNotifierItem", "/StatusNotifierItem", "steam");
    let items = loop {
        let items = fixture.next_items();
        if items != json!([]) {
            break items;
        }
    };
    assert_eq!(
        items,
        json!([{ "address": format!("{}/StatusNotifierItem", real.unique_name().unwrap()), "id": "steam", "title": "steam title" }])
    );
}

#[test]
fn one_app_cant_fill_the_tray() {
    let fixture = Fixture::new("per-app");
    let _tray = fixture.tray(None);
    let app = fixture.connect();
    for n in 0..MAX_ITEMS_PER_APP {
        let item = Item { id: format!("item{n}"), title: String::new(), activated: Arc::default() };
        serve_item(&app, None, &format!("/Item{n}"), &format!("/Item{n}"), item);
    }
    assert!(zbus::block_on(register(&app, "/OneMore")).is_err(), "past the cap is refused");
    let _other = put_up(&fixture, None, "/StatusNotifierItem", "/StatusNotifierItem", "steam");
    wait_until(WAIT, "the other app's item to be registered", || {
        watcher_property::<Vec<String>>(&app, "RegisteredStatusNotifierItems").len() > MAX_ITEMS_PER_APP
    });
}

fn entry(id: i32, label: &str, more: Vec<(&'static str, zbus::OwnedVariant)>, children: Vec<MenuNode>) -> MenuNode {
    let mut props = vec![
        ("label", OwnedVariant::from(zbus::Str::from(label.to_owned()))),
        ("enabled", true.into()),
        ("visible", true.into()),
    ];
    props.extend(more);
    MenuNode(id, props, children)
}

fn separator(id: i32) -> MenuNode {
    MenuNode(id, vec![("type", OwnedVariant::from(zbus::Str::from("separator")))], vec![])
}

fn discord_menu() -> MenuNode {
    let checkmark =
        || vec![("toggle-type", OwnedVariant::from(zbus::Str::from("checkmark"))), ("toggle-state", 1i32.into())];
    let submenu = vec![("children-display", OwnedVariant::from(zbus::Str::from("submenu")))];
    let hidden = vec![("visible", OwnedVariant::from(false))];
    MenuNode(
        0,
        vec![("children-display", OwnedVariant::from(zbus::Str::from("submenu")))],
        vec![
            entry(1, "Open Discord", vec![], vec![]),
            separator(2),
            entry(3, "Mute", checkmark(), vec![]),
            entry(4, "Voice && Video", submenu, vec![entry(5, "Input Device", vec![], vec![])]),
            entry(6, "Update Ready!", hidden, vec![]),
            separator(7),
            entry(8, "Quit Discord", vec![], vec![]),
        ],
    )
}

#[test]
fn an_item_s_picture_status_and_menu_are_read_for_the_gpui_ui() {
    let fixture = Fixture::new("look");
    std::fs::create_dir_all(fixture.dir.join("pictures")).unwrap();
    std::fs::write(fixture.dir.join("pictures/0-old.png"), b"left by an earlier novad").unwrap();
    let tray = fixture.tray(None);
    assert!(!fixture.dir.join("pictures/0-old.png").exists(), "emptied at start");

    let secondary = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let clicked = Arc::new(Mutex::new(Vec::new()));
    let shown = Arc::new(Mutex::new(Vec::new()));
    let app = fixture.connect();
    let menu = Menu { root: discord_menu(), revision: 4, clicked: Arc::clone(&clicked), shown: Arc::clone(&shown) };
    zbus::block_on(app.object_server().at("/MenuBar", menu)).unwrap();
    let item = LookItem {
        id: "chrome_status_icon_1".into(),
        pixmaps: vec![RED_DOT.clone()],
        secondary: Arc::clone(&secondary),
        ..LookItem::default()
    };
    serve_item(&app, None, "/StatusNotifierItem", "/StatusNotifierItem", item.clone());
    let address = format!("{}/StatusNotifierItem", app.unique_name().unwrap());

    let items = fixture.next_items();
    let icon = PathBuf::from(items[0]["icon"].as_str().expect("a picture"));
    assert!(icon.starts_with(fixture.dir.join("pictures")) && icon.is_file(), "{icon:?}");
    assert_eq!(items[0]["has_menu"], true);
    assert!(items[0].get("attention").is_none());

    item.change_status(&app, "/StatusNotifierItem", "NeedsAttention");
    assert_eq!(fixture.next_items()[0]["attention"], true);

    let level = tray.menu_level(&address, 0).unwrap();
    assert_eq!(*shown.lock().unwrap(), [0], "told before it's read");
    let labels: Vec<&str> = level.entries.iter().map(|entry| entry.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Open Discord", "", "Mute", "Voice && Video", "", "Quit Discord"],
        "the hidden entry is left out"
    );
    assert!(level.entries[1].separator);
    assert_eq!((level.entries[2].toggle, level.entries[2].checked), (nova_tray_api::Toggle::Checkmark, true));
    assert!(level.entries[3].submenu && !level.entries[0].submenu);
    let inner = tray.menu_level(&address, 4).unwrap();
    assert_eq!(inner.entries.iter().map(|entry| entry.id).collect::<Vec<_>>(), [5]);

    tray.run_menu_entry(&address, 0, 3, "Mute").unwrap();
    assert_eq!(*clicked.lock().unwrap(), [3]);

    tray.secondary_activate(&address).unwrap();
    assert_eq!(secondary.load(Ordering::SeqCst), 1);

    drop(app);
    assert_eq!(fixture.next_items(), json!([]));
    assert!(!icon.exists(), "its picture goes with it");
    tray.stop();
}

fn superwhisper_menu(language: &str) -> MenuNode {
    let submenu = || vec![("children-display", OwnedVariant::from(zbus::Str::from("submenu")))];
    let choice = |id: i32, label: &str| {
        let on = i32::from(label == language);
        let radio = vec![("toggle-type", OwnedVariant::from(zbus::Str::from("radio"))), ("toggle-state", on.into())];
        entry(id, label, radio, vec![])
    };
    let languages = vec![choice(1000, "Automatic"), choice(1001, "English")];
    let settings = entry(41, "Settings…", vec![], vec![]);
    let top = vec![entry(10, &format!("Language · {language}"), submenu(), languages), separator(40), settings];
    MenuNode(0, submenu(), top)
}

#[test]
fn a_click_lands_in_a_menu_that_was_built_again_but_never_on_another_entry() {
    let fixture = Fixture::new("rebuilt-menu");
    let tray = fixture.tray(None);
    let clicked = Arc::new(Mutex::new(Vec::new()));
    let app = fixture.connect();
    let menu =
        Menu { root: superwhisper_menu("English"), revision: 2, clicked: Arc::clone(&clicked), shown: Arc::default() };
    zbus::block_on(app.object_server().at("/MenuBar", menu)).unwrap();
    let item = LookItem { id: "superwhisper".into(), pixmaps: vec![RED_DOT.clone()], ..LookItem::default() };
    serve_item(&app, None, "/StatusNotifierItem", "/StatusNotifierItem", item);
    let address = format!("{}/StatusNotifierItem", app.unique_name().unwrap());
    fixture.next_items();
    let rebuild = |root: MenuNode, revision: u32| {
        zbus::block_on(async {
            let iface = app.object_server().interface::<_, Menu>("/MenuBar").await.unwrap();
            let mut menu = iface.get_mut().await;
            (menu.root, menu.revision) = (root, revision);
            drop(menu);
            Menu::layout_updated(iface.signal_emitter(), revision, 0).await.unwrap();
        });
    };

    tray.menu_level(&address, 0).unwrap();
    rebuild(superwhisper_menu("English"), 3);
    tray.run_menu_entry(&address, 0, 41, "Settings…").unwrap();
    tray.menu_level(&address, 10).unwrap();
    rebuild(superwhisper_menu("English"), 4);
    tray.run_menu_entry(&address, 10, 1000, "Automatic").unwrap();
    assert_eq!(*clicked.lock().unwrap(), [41, 1000]);

    let mut other = superwhisper_menu("Automatic");
    other.2[2] = entry(41, "Quit Superwhisper", vec![], vec![]);
    rebuild(other, 5);
    let refused = tray.run_menu_entry(&address, 0, 41, "Settings…").unwrap_err();
    assert!(refused.contains("no longer has"), "{refused}");
    for (level, id, label) in [(10, 41, "Quit Superwhisper"), (0, 10, "Language · Automatic"), (0, 40, "")] {
        assert!(tray.run_menu_entry(&address, level, id, label).is_err(), "{label:?} can't be clicked in {level}");
    }
    assert_eq!(*clicked.lock().unwrap(), [41, 1000], "nothing else was clicked");
    tray.stop();
}

#[test]
fn a_passive_item_is_left_out_until_it_says_active() {
    let fixture = Fixture::new("passive");
    let apps = fixture.dir.join("share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("discord.desktop"), "[Desktop Entry]\nType=Application\nName=Discord\nExec=true\n")
        .unwrap();
    let apps = AppIndex::of(Some(&fixture.dir.join("share")), &fixture.logger);
    wait_until(WAIT, "the index to find discord.desktop", || apps.find_app(&["discord".into()]).is_some());
    fixture.run_in_unit("app-discord-375306.scope");
    let tray = fixture.tray(Some(apps));

    let app = fixture.connect();
    let item = LookItem { id: "discord".into(), pixmaps: vec![RED_DOT.clone()], ..LookItem::default() };
    *item.status.lock().unwrap() = "Passive".into();
    serve_item(&app, None, DEFAULT_ITEM_PATH, DEFAULT_ITEM_PATH, item.clone());
    assert_eq!(fixture.next_items(), json!([]), "passive from the start");
    assert!(tray.has_app("discord.desktop"), "it still runs, in the tray");
    assert_eq!(tray.activate_app("discord.desktop"), Ok(true), "the launcher can still show its window");

    item.change_status(&app, DEFAULT_ITEM_PATH, "Active");
    let items = fixture.next_items();
    assert_eq!(items[0]["id"], "discord");
    assert!(items[0]["icon"].is_string(), "{items}");
    item.change_status(&app, DEFAULT_ITEM_PATH, "Passive");
    assert_eq!(fixture.next_items(), json!([]));
    item.change_status(&app, DEFAULT_ITEM_PATH, "NeedsAttention");
    assert_eq!(fixture.next_items()[0]["attention"], true);
    tray.stop();
}

#[test]
fn an_icon_the_app_was_too_busy_to_tell_is_read_again() {
    let fixture = Fixture::new("busy");
    let tray = fixture.tray(None);
    let app = fixture.connect();
    let item = LookItem { id: "steam".into(), pixmaps: vec![RED_DOT.clone()], ..LookItem::default() };
    item.silent.store(true, Ordering::SeqCst);
    serve_item(&app, None, DEFAULT_ITEM_PATH, DEFAULT_ITEM_PATH, item.clone());
    let items = fixture.next_items();
    assert_eq!(items[0]["id"], "steam");
    assert!(items[0].get("icon").is_none(), "not told yet: {items}");
    item.silent.store(false, Ordering::SeqCst);
    let items = fixture.next_items();
    assert!(items[0]["icon"].is_string(), "read again with no change signalled: {items}");
    tray.stop();
}

#[test]
fn a_passive_item_too_busy_to_say_it_is_active_still_comes_back() {
    let fixture = Fixture::new("busy-passive");
    let tray = fixture.tray(None);
    let app = fixture.connect();
    let item = LookItem { id: "steam".into(), ..LookItem::default() };
    *item.status.lock().unwrap() = "Passive".into();
    serve_item(&app, None, DEFAULT_ITEM_PATH, DEFAULT_ITEM_PATH, item.clone());
    assert_eq!(fixture.next_items(), json!([]));
    item.silent.store(true, Ordering::SeqCst);
    item.change_status(&app, DEFAULT_ITEM_PATH, "Active");
    nova_test_support::settle(CALL_TIMEOUT / 2);
    item.silent.store(false, Ordering::SeqCst);
    assert_eq!(fixture.next_items()[0]["id"], "steam");
    tray.stop();
}

#[test]
fn an_xpm_in_the_item_s_own_folder_shows_when_there_is_nothing_else() {
    let fixture = Fixture::new("xpm");
    let own = fixture.dir.join("own/22x22");
    std::fs::create_dir_all(&own).unwrap();
    let xpm = own.join("old-app.xpm");
    std::fs::write(&xpm, "/* XPM */").unwrap();
    let tray = fixture.tray(None);
    let only_xpm = LookItem {
        id: "old-app".into(),
        icon_name: "old-app".into(),
        icon_theme_path: fixture.dir.join("own").to_string_lossy().into_owned(),
        ..LookItem::default()
    };
    let with_pixels = LookItem { pixmaps: vec![RED_DOT.clone()], ..only_xpm.clone() };
    let app = fixture.connect();
    serve_item(&app, None, "/OnlyXpm", "/OnlyXpm", only_xpm);
    assert_eq!(fixture.next_items()[0]["icon"], json!(xpm));
    serve_item(&app, None, "/WithPixels", "/WithPixels", with_pixels);
    let icon = PathBuf::from(fixture.next_items()[1]["icon"].as_str().unwrap());
    assert!(icon.starts_with(fixture.dir.join("pictures")), "{icon:?}");
    tray.stop();
}

#[test]
fn only_pixels_that_fit_are_copied_from_an_app() {
    let fixture = Fixture::new("huge");
    let tray = fixture.tray(None);
    let app = fixture.connect();
    let huge = (512, 512, vec![255; 512 * 512 * 4]);
    let lying = (2, 2, vec![255; 4]);
    let pixmaps = vec![huge, lying, RED_DOT.clone()];
    let item = LookItem { id: "steam".into(), pixmaps, ..LookItem::default() };
    serve_item(&app, None, DEFAULT_ITEM_PATH, DEFAULT_ITEM_PATH, item);
    assert!(fixture.next_items()[0]["icon"].is_string(), "the one that fits shows");

    let owner = app.unique_name().unwrap().to_string();
    let host = fixture.connect();
    let LookAnswer::Props(props) = zbus::block_on(item_look(&host, &owner, DEFAULT_ITEM_PATH)) else {
        panic!("the item tells its look");
    };
    assert_eq!(props.icon_pixmap, std::slice::from_ref(&*RED_DOT));
    tray.stop();
}
