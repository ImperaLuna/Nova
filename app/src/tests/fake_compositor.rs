use super::*;

pub(super) const SECOND_WINDOW: &str = "0x56ba8fd9b880";
pub(super) const OPENED_WINDOW: &str = "0x56ba8fd9c990";

pub(super) struct FakeCompositor {
    requests: Arc<Mutex<Vec<String>>>,
    windows: Arc<Mutex<Vec<Value>>>,
    pub(super) workspaces: Arc<Mutex<Vec<Value>>>,
}

impl FakeCompositor {
    pub(super) fn recorded(compositor: &str, file: &str) -> String {
        let dir = nova_compositor::recorded_dir().join(compositor);
        std::fs::read_to_string(dir.join(file)).unwrap()
    }

    pub(super) fn answer(&self, socket: &Path, respond: impl Fn(&str) -> String + Send + Sync + 'static) {
        let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
        let (requests, respond) = (Arc::clone(&self.requests), Arc::new(respond));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (requests, respond) = (Arc::clone(&requests), Arc::clone(&respond));
                std::thread::spawn(move || {
                    let mut stream = stream.unwrap();
                    let mut request = String::new();
                    BufReader::new(&stream).read_line(&mut request).unwrap();
                    let request = request.trim().to_owned();
                    let reply = respond(&request);
                    lock(&requests).push(request);
                    stream.write_all(reply.as_bytes()).unwrap();
                    let _ = std::io::copy(&mut stream, &mut std::io::sink());
                });
            }
        });
    }

    pub(super) fn stream(socket: &Path, events: String) {
        let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                stream.write_all(events.as_bytes()).unwrap();
                std::thread::spawn(move || std::io::copy(&mut stream, &mut std::io::sink()));
            }
        });
    }

    pub(super) fn hyprland(dir: &Path) -> (Self, Box<dyn nova_compositor::Backend>) {
        const INSTANCE: &str = "recorded";
        let instance = dir.join("hypr").join(INSTANCE);
        std::fs::create_dir_all(&instance).unwrap();
        let steps: Vec<Value> = serde_json::from_str(&Self::recorded("hyprland", "steps.json")).unwrap();
        let last = format!("{:02}", steps.len() - 1);
        let list = |query: &str| -> Arc<Mutex<Vec<Value>>> {
            let recorded = Self::recorded("hyprland", &format!("{last}/{query}.json"));
            Arc::new(Mutex::new(serde_json::from_str(&recorded).unwrap()))
        };
        let fake = Self { requests: Arc::default(), windows: list("clients"), workspaces: list("workspaces") };
        let (windows, workspaces) = (Arc::clone(&fake.windows), Arc::clone(&fake.workspaces));
        let events = Self::recorded("hyprland", "events.txt");
        Self::stream(&instance.join(".socket2.sock"), events);
        let dispatchers: Value = serde_json::from_str(&Self::recorded("hyprland-0.57", "dispatch.json")).unwrap();
        fake.answer(&instance.join(".socket.sock"), move |request| {
            if request == "j/clients" {
                return json!(*lock(&windows)).to_string();
            }
            if request == "j/workspaces" {
                return json!(*lock(&workspaces)).to_string();
            }
            if let Some(query) = request.strip_prefix("j/") {
                return Self::recorded("hyprland", &format!("{last}/{query}.json"));
            }
            request.strip_prefix("dispatch ").map_or_else(|| "ok".into(), |sent| Self::dispatched(&dispatchers, sent))
        });
        let runtime_dir = dir.to_owned();
        let backend = nova_compositor::detect(|name| match name {
            "HYPRLAND_INSTANCE_SIGNATURE" => Some(INSTANCE.into()),
            "XDG_RUNTIME_DIR" => Some(runtime_dir.clone().into()),
            _ => None,
        })
        .unwrap();
        (fake, backend)
    }

    fn dispatched(recorded: &Value, dispatcher: &str) -> String {
        let Some(built) = recorded["built"][dispatcher].as_str() else {
            panic!("record {dispatcher:?} in hyprland-0.57/dispatch.json with scripts/record-hyprland-dispatch.py")
        };
        match built.trim() {
            "userdata" => recorded["dispatched"]["hl.dsp.no_op()"].as_str().unwrap().to_owned(),
            _ => built.to_owned(),
        }
    }

    pub(super) fn open_window(&self, class: &str) {
        let mut windows = lock(&self.windows);
        let mut window = windows[0].clone();
        window["address"] = OPENED_WINDOW.into();
        window["workspace"] = json!({"id": 1, "name": "1"});
        for field in ["class", "initialClass", "title", "initialTitle"] {
            window[field] = class.into();
        }
        windows.push(window);
    }

    pub(super) fn add_workspace(&self, address: &str, name: &str) {
        let mut workspaces = lock(&self.workspaces);
        let monitor = workspaces[0]["monitor"].clone();
        workspaces.push(json!({"address": address, "type": "normal", "name": name, "monitor": monitor}));
    }

    pub(super) fn focusing(address: &str) -> String {
        format!(r#"dispatch hl.dsp.focus({{ window = "address:{address}" }})"#)
    }

    pub(super) fn actions(&self) -> Vec<String> {
        lock(&self.requests).iter().filter(|request| request.starts_with("dispatch ")).cloned().collect()
    }
}

pub(super) fn follow_to_the_end(novad: &TestDaemon) -> (Client, Value) {
    let mut client = novad.connect();
    client.request(1, "subscribe", Some(json!({"topics": ["compositor"]})));
    loop {
        let desktop = client.next_event("compositor");
        let names: Vec<&str> = desktop["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|output| output["workspaces"].as_array().unwrap())
            .map(|workspace| workspace["name"].as_str().unwrap())
            .collect();
        if desktop["keyboard_layout"] == "German"
            && (names.contains(&"web") || names.contains(&"magic"))
            && desktop.get("focused_window").is_none()
        {
            return (client, desktop);
        }
    }
}

pub(super) fn workspace_id(desktop: &Value, name: &str) -> i64 {
    desktop["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|output| output["workspaces"].as_array().unwrap())
        .find(|workspace| workspace["name"] == name)
        .and_then(|workspace| workspace["id"].as_i64())
        .unwrap()
}

pub(super) fn focused_output(desktop: &Value) -> String {
    let outputs = desktop["outputs"].as_array().unwrap();
    outputs.iter().find(|output| output["focused"] == true).unwrap()["name"].as_str().unwrap().to_owned()
}
