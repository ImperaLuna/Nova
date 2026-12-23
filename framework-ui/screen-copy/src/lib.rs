mod capture;
mod gpu;
mod picture;
mod power;
mod wayland;

pub use picture::{COLUMNS, Pixel, ROWS, SmallCopy, Spot};
pub use power::{Power, follow_power};

use futures::channel::oneshot;
use gpu::Graphics;
use std::fmt::{self, Display, Formatter};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    Unsupported(String),
    Failed(String),
}

impl Problem {
    pub(crate) fn failed(doing: &str, error: impl Display) -> Self {
        Self::Failed(format!("{doing}: {error}"))
    }
}

impl Display for Problem {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(why) | Self::Failed(why) => out.write_str(why),
        }
    }
}

type Answer = Result<SmallCopy, Problem>;

struct Asked {
    output: String,
    answer: oneshot::Sender<Answer>,
}

pub struct Copier {
    asks: Option<Sender<Asked>>,
    thread: Option<JoinHandle<()>>,
}

impl Copier {
    pub fn start() -> std::io::Result<Self> {
        let (asks, asked) = channel();
        let thread = std::thread::Builder::new().name("screen-copy".into()).spawn(move || answer_all(&asked))?;
        Ok(Self { asks: Some(asks), thread: Some(thread) })
    }

    pub fn copy(&self, output: &str) -> impl Future<Output = Answer> + use<> {
        let (answer, answered) = oneshot::channel();
        let asked = Asked { output: output.into(), answer };
        let sent = self.asks.as_ref().is_some_and(|asks| asks.send(asked).is_ok());
        async move {
            let stopped = || Problem::Failed("the copying thread stopped".into());
            if sent { answered.await.unwrap_or_else(|_| Err(stopped())) } else { Err(stopped()) }
        }
    }
}

impl Drop for Copier {
    fn drop(&mut self) {
        drop(self.asks.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn answer_all(asked: &Receiver<Asked>) {
    let mut graphics = Graphics::default();
    while let Ok(Asked { output, answer }) = asked.recv() {
        if answer.is_canceled() {
            continue;
        }
        let copied = capture::copy(&mut graphics, &output);
        if copied.is_err() {
            graphics.close_device();
        }
        let _ = answer.send(copied);
    }
}
