//! A private resource of a built-in player. Only the player gets a reader.
//! No request can name a host, file, pane, or second recording.
use std::{cell::Cell, fmt, rc::Rc, sync::Arc};

const CHUNK: usize = 1024 * 1024;
const MAX_REQUESTS: usize = 3;

pub(crate) type Deliver = Box<dyn FnOnce(Option<&[u8]>)>;
type Reader = dyn Fn(usize, usize, Deliver);

struct Request {
    offset: usize,
    length: usize,
    fields: Vec<(&'static str, String)>,
    finish: Box<dyn FnOnce(Response<'_>)>,
}

#[derive(Clone)]
pub(crate) struct Player {
    mime: &'static str,
    size: usize,
    read: Rc<Reader>,
    active: Rc<Cell<usize>>,
    waiting: Rc<Cell<Option<Request>>>,
}

impl fmt::Debug for Player {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Player")
            .field("mime", &self.mime)
            .field("size", &self.size)
            .finish()
    }
}
impl PartialEq for Player {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.read, &other.read)
    }
}

/// Some engines send open-ended requests even when seeking. End the response
/// early at a chunk boundary and advertise the actual end and total length.
fn interval(header: &str, size: usize) -> Option<(usize, usize)> {
    let (begin, end) = header.strip_prefix("bytes=")?.split_once('-')?;
    let number = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse::<usize>().ok())
            .flatten()
    };
    let (begin, end) = if begin.is_empty() {
        (size.saturating_sub(number(end)?), size)
    } else {
        (
            number(begin)?,
            if end.is_empty() {
                size
            } else {
                number(end)?.saturating_add(1).min(size)
            },
        )
    };
    (begin < end).then(|| (begin, (end - begin).min(CHUNK)))
}

pub(crate) struct Response<'a> {
    pub status: u16,
    pub fields: Vec<(&'static str, String)>,
    pub body: &'a [u8],
}

impl Player {
    pub(crate) fn new(
        mime: &'static str,
        size: usize,
        read: impl Fn(usize, usize, Deliver) + 'static,
    ) -> Self {
        Self {
            mime,
            size,
            read: Rc::new(read),
            active: Rc::new(Cell::new(0)),
            waiting: Rc::new(Cell::new(None)),
        }
    }

    pub(crate) fn page(&self) -> Arc<str> {
        let tag = if self.mime.starts_with("video/") {
            "video"
        } else {
            "audio"
        };
        include_str!("player.html")
            .replace("MEDIA_TAG", tag)
            .replace("FILE_SIZE", &format_size(self.size))
            .into()
    }

    pub(crate) fn matches(&self, address: &str, origin: &str) -> bool {
        address.strip_prefix(origin) == Some("media")
    }

    pub(crate) fn serve(&self, range: &str, finish: impl FnOnce(Response<'_>) + 'static) {
        let size = self.size;
        let mut fields = vec![
            ("Cache-Control", "no-store".to_string()),
            ("X-Content-Type-Options", "nosniff".to_string()),
            ("Accept-Ranges", "bytes".to_string()),
        ];
        let Some((offset, length)) = interval(range, size) else {
            fields.push(("Content-Range", format!("bytes */{size}")));
            return finish(Response {
                status: 416,
                fields,
                body: &[],
            });
        };
        let request = Request {
            offset,
            length,
            fields,
            finish: Box::new(finish),
        };
        // Superseded seeks may still occupy all the host slots. Reserve the
        // next one for the most recent seek without building a backlog.
        if self.active.get() >= MAX_REQUESTS {
            if let Some(old) = self.waiting.replace(Some(request)) {
                (old.finish)(Response {
                    status: 503,
                    fields: old.fields,
                    body: &[],
                });
            }
        } else {
            self.start(request);
        }
    }

    fn start(&self, request: Request) {
        let Request {
            offset,
            length,
            mut fields,
            finish,
        } = request;
        self.active.set(self.active.get() + 1);
        let player = self.clone();
        let size = self.size;
        (self.read)(
            offset,
            length,
            Box::new(move |bytes| {
                player.active.set(player.active.get() - 1);
                if let Some(next) = player.waiting.take() {
                    player.start(next);
                }
                let Some(body) = bytes.and_then(|b| b.get(..length)) else {
                    return finish(Response {
                        status: 503,
                        fields,
                        body: &[],
                    });
                };
                fields.push(("Content-Type", player.mime.into()));
                fields.push(("Content-Length", length.to_string()));
                fields.push((
                    "Content-Range",
                    format!("bytes {offset}-{}/{size}", offset + length - 1),
                ));
                finish(Response {
                    status: 206,
                    fields,
                    body,
                });
            }),
        );
    }
}

fn format_size(size: usize) -> String {
    if size >= 1024 * CHUNK {
        format!("{:.1} GiB", size as f64 / (1024 * CHUNK) as f64)
    } else if size >= CHUNK {
        format!("{:.1} MiB", size as f64 / CHUNK as f64)
    } else {
        format!("{} KiB", size.div_ceil(1024))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rapid_seeks_keep_the_latest_position_waiting_for_a_free_slot() {
        use std::{cell::RefCell, collections::VecDeque};
        let reads = Rc::new(RefCell::new(VecDeque::new()));
        let requests = reads.clone();
        let player = Player::new("audio/wav", 100, move |offset, _, done| {
            requests.borrow_mut().push_back((offset, done));
        });
        let replies = Rc::new(RefCell::new(Vec::new()));
        for i in 0..5 {
            let sent = replies.clone();
            player.serve(&format!("bytes={i}-{i}"), move |response| {
                sent.borrow_mut().push((i, response.status));
            });
        }
        assert_eq!(reads.borrow().len(), 3);
        assert_eq!(*replies.borrow(), [(3, 503)]);
        for expected in [0, 1, 2, 4] {
            let (offset, done) = reads.borrow_mut().pop_front().unwrap();
            assert_eq!(offset, expected);
            done(Some(b"1"));
        }
        assert_eq!(*replies.borrow().last().unwrap(), (4, 206));
        assert!(reads.borrow().is_empty());
    }
    #[test]
    fn only_a_single_bounded_range_of_the_one_recording() {
        assert_eq!(interval("bytes=56-", 100 * CHUNK), Some((56, CHUNK)));
        assert_eq!(interval("bytes=1-3", 5), Some((1, 3)));
        assert_eq!(interval("bytes=-12", 5), Some((0, 5)));
        for bad in [
            "",
            "bytes=-0",
            "bytes=5-",
            "bytes=2-1",
            "bytes=0-1,2-3",
            "bytes=+1-",
            "bytes=0-18446744073709551616",
        ] {
            assert!(interval(bad, 5).is_none());
        }
        let audio = Player::new("audio/wav", 5, |at, len, done| {
            assert_eq!((at, len), (2, 3));
            done(Some(b"abc"));
        });
        let origin = "https://one.invalid/";
        assert!(audio.matches("https://one.invalid/media", origin));
        for url in [
            "https://two.invalid/media",
            "https://one.invalid/media?file=x",
            "https://one.invalid/other",
        ] {
            assert!(!audio.matches(url, origin));
        }
        audio.serve("bytes=2-", |reply| {
            assert_eq!(reply.status, 206);
            assert_eq!(reply.body, b"abc");
            assert!(reply
                .fields
                .contains(&("Content-Range", "bytes 2-4/5".into())));
        });
        audio.serve("bytes=5-", |reply| assert_eq!(reply.status, 416));
        for mime in ["audio/wav", "video/mp4"] {
            let page = Player::new(mime, CHUNK, |_, _, _| panic!()).page();
            assert!(page.contains("preload=\"none\"") && page.contains("event.isTrusted"));
            assert!(page.contains("Try again"));
            assert!(!page.contains("autoplay") && !page.contains(" src="));
        }
    }
}
