use crate::{WATCHER_NAME, WATCHER_PATH};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use zbus::{Connection, interface};

pub struct FakeProcess<'a> {
    pub pid: u32,
    pub comm: &'a str,
    pub cmdline: &'a str,
    pub session: u32,
    pub started: u64,
}

pub struct FakeUnit<'a> {
    pub proc: &'a Path,
    pub cgroups: &'a Path,
    pub name: &'a str,
}

impl FakeUnit<'_> {
    pub fn holds(&self, processes: &[FakeProcess]) {
        let cgroup = format!("user.slice/app.slice/{}", self.name);
        for FakeProcess { pid, comm, cmdline, session, started } in processes {
            let dir = self.proc.join(pid.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("comm"), format!("{comm}\n")).unwrap();
            std::fs::write(dir.join("cmdline"), format!("{cmdline}\0")).unwrap();
            std::fs::write(dir.join("cgroup"), format!("0::/{cgroup}\n")).unwrap();
            let stat = format!("{pid} ({comm}) S 1 {pid} {session} 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {started} 0 0\n");
            std::fs::write(dir.join("stat"), stat).unwrap();
        }
        let folder = self.cgroups.join(cgroup);
        std::fs::create_dir_all(&folder).unwrap();
        let pids: String = processes.iter().map(|process| format!("{}\n", process.pid)).collect();
        std::fs::write(folder.join("cgroup.procs"), pids).unwrap();
    }
}

pub struct Item {
    pub id: String,
    pub title: String,
    pub activated: Arc<std::sync::atomic::AtomicUsize>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn id(&self) -> String {
        self.id.clone()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        self.title.clone()
    }

    fn activate(&self, _x: i32, _y: i32) {
        self.activated.fetch_add(1, Ordering::SeqCst);
    }
}

pub fn serve_item(
    connection: &Connection,
    name: Option<&str>,
    path: &str,
    service: &str,
    item: impl zbus::object_server::Interface,
) {
    zbus::block_on(async {
        connection.object_server().at(path, item).await.unwrap();
        if let Some(name) = name {
            connection.request_name(name).await.unwrap();
        }
        register(connection, service).await.unwrap();
    });
}

pub(crate) async fn register(connection: &Connection, service: &str) -> zbus::Result<zbus::Message> {
    let method = "RegisterStatusNotifierItem";
    connection.call_method(Some(WATCHER_NAME), WATCHER_PATH, Some(WATCHER_NAME), method, &(service,)).await
}

pub struct MenuOnlyItem {
    pub id: String,
    pub title: String,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl MenuOnlyItem {
    #[zbus(property)]
    fn id(&self) -> String {
        self.id.clone()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        self.title.clone()
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {}
}

#[derive(Default, Clone)]
pub struct LookItem {
    pub id: String,
    pub status: Arc<std::sync::Mutex<String>>,
    pub silent: Arc<std::sync::atomic::AtomicBool>,
    pub icon_name: String,
    pub icon_theme_path: String,
    pub pixmaps: Vec<(i32, i32, Vec<u8>)>,
    pub secondary: Arc<std::sync::atomic::AtomicUsize>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl LookItem {
    #[zbus(property)]
    fn id(&self) -> String {
        self.id.clone()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    async fn status(&self) -> String {
        if self.silent.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        self.status.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        self.icon_name.clone()
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> String {
        self.icon_theme_path.clone()
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        self.pixmaps.clone()
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> zbus::OwnedObjectPath {
        zbus::OwnedObjectPath::try_from("/MenuBar").unwrap()
    }

    fn activate(&self, _x: i32, _y: i32) {}

    fn secondary_activate(&self, _x: i32, _y: i32) {
        self.secondary.fetch_add(1, Ordering::SeqCst);
    }

    #[zbus(signal)]
    pub async fn new_status(emitter: &zbus::object_server::SignalEmitter<'_>, status: &str) -> zbus::Result<()>;
}

impl LookItem {
    pub fn change_status(&self, connection: &Connection, path: &str, status: &str) {
        *self.status.lock().unwrap() = status.into();
        zbus::block_on(async {
            let emitter = zbus::object_server::SignalEmitter::new(connection, path).unwrap();
            Self::new_status(&emitter, status).await.unwrap();
        });
    }
}

pub struct MenuNode(pub i32, pub Vec<(&'static str, zbus::OwnedVariant)>, pub Vec<MenuNode>);

pub struct Menu {
    pub root: MenuNode,
    pub revision: u32,
    pub clicked: Arc<std::sync::Mutex<Vec<i32>>>,
    pub shown: Arc<std::sync::Mutex<Vec<i32>>>,
}

pub type Layout = (i32, std::collections::HashMap<String, zbus::OwnedVariant>, Vec<zbus::OwnedVariant>);

fn layout(node: &MenuNode, depth: i32) -> Layout {
    let MenuNode(id, props, children) = node;
    let props = props.iter().map(|(name, value)| ((*name).to_string(), value.try_clone().unwrap())).collect();
    let children = if depth == 0 {
        Vec::new()
    } else {
        children
            .iter()
            .map(|child| zbus::OwnedVariant::try_from(zbus::Variant::from(layout(child, depth - 1))).unwrap())
            .collect()
    };
    (*id, props, children)
}

fn find(node: &MenuNode, id: i32) -> Option<&MenuNode> {
    if node.0 == id {
        return Some(node);
    }
    node.2.iter().find_map(|child| find(child, id))
}

#[interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(&self, parent: i32, depth: i32, _names: Vec<String>) -> zbus::fdo::Result<(u32, Layout)> {
        let node =
            find(&self.root, parent).ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("no entry {parent}")))?;
        Ok((self.revision, layout(node, depth)))
    }

    fn about_to_show(&self, id: i32) -> bool {
        self.shown.lock().unwrap().push(id);
        false
    }

    fn event(&self, id: i32, event: &str, _data: zbus::OwnedVariant, _timestamp: u32) {
        if event == "clicked" {
            self.clicked.lock().unwrap().push(id);
        }
    }

    #[zbus(signal)]
    pub async fn layout_updated(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}
