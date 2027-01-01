use crate::{player, web};
use nova_base::lock;
use serde::Deserialize;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const HTTPS_SCHEME: &str = "https://";
const HOSTS: [&str; 3] = ["www.youtube.com", "m.youtube.com", "youtube.com"];
const WATCH_PAGE: &str = "watch";
const WATCH_PARAMETER: &str = "v=";
const VIDEO_FOLDERS: [&str; 2] = ["shorts/", "live/"];
const ID_LENGTH: usize = 11;
const MAX_ANSWER_BYTES: u64 = 64 * 1024;
const MAX_KEPT: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoId(String);

#[derive(Debug, Clone, PartialEq)]
pub struct Video {
    pub title: String,
    pub channel: String,
    pub cover_url: String,
}

#[derive(Deserialize)]
struct Answer {
    title: String,
    author_name: String,
}

pub type LookUp = Arc<dyn Fn(&VideoId) -> Result<Video, String> + Send + Sync>;

pub struct Videos {
    look_up: LookUp,
    kept: Mutex<VecDeque<(VideoId, Video)>>,
}

impl VideoId {
    pub fn in_url(url: &str) -> Option<Self> {
        let (host, page) = url.strip_prefix(HTTPS_SCHEME)?.split_once('/')?;
        if !HOSTS.contains(&host) {
            return None;
        }
        let page = page.split('#').next()?;
        let (path, query) = page.split_once('?').unwrap_or((page, ""));
        let id = if path == WATCH_PAGE {
            query.split('&').find_map(|parameter| parameter.strip_prefix(WATCH_PARAMETER))?
        } else {
            VIDEO_FOLDERS.iter().find_map(|folder| path.strip_prefix(folder))?.trim_end_matches('/')
        };
        let valid = id.len() == ID_LENGTH && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        valid.then(|| Self(id.to_string()))
    }
}

impl Videos {
    pub fn new(look_up: LookUp) -> Self {
        Self { look_up, kept: Mutex::new(VecDeque::new()) }
    }

    pub fn known(&self, id: &VideoId) -> Option<Video> {
        lock(&self.kept).iter().find(|(kept, _)| kept == id).map(|(_, video)| video.clone())
    }

    pub fn find(&self, id: &VideoId) -> Result<Video, String> {
        let video = (self.look_up)(id)?;
        let mut kept = lock(&self.kept);
        kept.retain(|(other, _)| other != id);
        kept.push_back((id.clone(), video.clone()));
        if kept.len() > MAX_KEPT {
            kept.pop_front();
        }
        Ok(video)
    }
}

pub fn look_up(id: &VideoId) -> Result<Video, String> {
    let url = format!("https://www.youtube.com/oembed?format=json&url=https://www.youtube.com/watch?v={}", id.0);
    video(id, &web::read(web::get(&url)?, &url, MAX_ANSWER_BYTES)?)
}

pub fn video(id: &VideoId, answer: &[u8]) -> Result<Video, String> {
    let answer: Answer = serde_json::from_slice(answer).map_err(|e| format!("YouTube's answer for {}: {e}", id.0))?;
    Ok(Video {
        title: player::cut(&answer.title),
        channel: player::cut(&answer.author_name),
        cover_url: format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", id.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(url: &str) -> Option<String> {
        VideoId::in_url(url).map(|id| id.0)
    }

    #[test]
    fn a_video_is_known_by_its_address() {
        let found = Some("5pQO2pXevQs".to_string());
        assert_eq!(id("https://www.youtube.com/watch?v=5pQO2pXevQs"), found);
        assert_eq!(id("https://m.youtube.com/watch?list=PL1&v=5pQO2pXevQs&t=5#comments"), found);
        assert_eq!(id("https://www.youtube.com/shorts/5pQO2pXevQs?feature=share"), found);
        assert_eq!(id("https://www.youtube.com/live/5pQO2pXevQs/"), found);
    }

    #[test]
    fn other_addresses_are_no_video() {
        for url in [
            "",
            "https://www.youtube.com/",
            "https://www.youtube.com/results?search_query=v=5pQO2pXevQs",
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/watch?v=5pQO2pXev%26",
            "https://music.youtube.com/watch?v=5pQO2pXevQs",
            "https://www.youtube.com.example.com/watch?v=5pQO2pXevQs",
            "https://example.com/https://www.youtube.com/watch?v=5pQO2pXevQs",
            "http://www.youtube.com/watch?v=5pQO2pXevQs",
        ] {
            assert_eq!(id(url), None, "{url}");
        }
    }

    #[test]
    fn an_answer_without_a_title_is_an_error() {
        let id = VideoId::in_url("https://www.youtube.com/watch?v=5pQO2pXevQs").unwrap();
        assert!(video(&id, b"Bad Request").is_err());
        assert!(video(&id, br#"{"author_name": "Theo"}"#).is_err());
    }

    #[test]
    fn answers_are_kept_and_the_oldest_goes() {
        let videos = Videos::new(Arc::new(|id| {
            Ok(Video { title: id.0.clone(), channel: String::new(), cover_url: String::new() })
        }));
        let ids: Vec<VideoId> = (0..=MAX_KEPT).map(|n| VideoId(format!("{n:011}"))).collect();
        for id in &ids {
            videos.find(id).unwrap();
        }
        assert_eq!(videos.known(&ids[0]), None);
        assert_eq!(videos.known(&ids[1]).unwrap().title, ids[1].0);
        assert_eq!(videos.known(&ids[MAX_KEPT]).unwrap().title, ids[MAX_KEPT].0);
    }
}
