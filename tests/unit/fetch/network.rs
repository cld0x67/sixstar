//! Cut lines, wrong files, several addresses, and what a request may go to.

use std::io::{Cursor, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use super::server::{Request, head, send_chunked, send_file, send_whole};
use super::*;

/// The old version is whole, and nothing that looks like a version is beside it.
fn assert_untouched(data: &Path, before: &Path, what: &str) {
    assert_eq!(
        tree(before),
        expected_tree(&[("tool.bin", "644 before")]),
        "{what}"
    );
    assert_eq!(versions(data), ["2.0"], "{what}");
}

fn loaded(folder: &Path) -> Vec<u8> {
    fs::read(folder.join("tool.bin")).expect("the fetched file")
}

#[test]
fn a_cut_download_goes_on_from_where_it_stopped() {
    let data = Scratch::new("cut");
    let file = noise(100_000);
    let served = file.clone();
    // The line is cut in the middle of the body, twice.
    let cuts = [Some(1), Some(50_000), None];
    let server = Server::start(move |number, request, stream| {
        send_file(stream, request, &served, "\"v1\"", cuts[number])
    });
    let package = plain("1.0", &file, &[server.address("file")]);
    let folder = fetch_quick(&data, &package, server.door).expect("fetch over a bad line");
    assert!(loaded(&folder) == file, "the fetched file");
    assert_eq!(server.starts(), [0, 1, 50_001]);
    let asked: Vec<_> = server.requests().into_iter().map(|r| r.if_range).collect();
    assert_eq!(asked, [None, Some("\"v1\"".into()), Some("\"v1\"".into())]);
}

#[test]
fn a_line_that_drops_again_and_again_still_brings_a_large_file() {
    let data = Scratch::new("many-cuts");
    let file = noise(1_000_000);
    let served = file.clone();
    let server = Server::start(move |_, request, stream| {
        send_file(stream, request, &served, "\"v1\"", Some(70_000))
    });
    let package = plain("1.0", &file, &[server.address("file")]);
    let folder = fetch_quick(&data, &package, server.door).expect("fetch over a bad line");
    assert!(loaded(&folder) == file, "the fetched file");
    let expected: Vec<usize> = (0..15).map(|number| number * 70_000).collect();
    assert_eq!(server.starts(), expected);
}

#[test]
fn the_next_call_goes_on_from_where_the_last_one_stopped() {
    let data = Scratch::new("next-call");
    let file = noise(10_000);
    let served = file.clone();
    let server = Server::start(move |number, request, stream| {
        send_file(
            stream,
            request,
            &served,
            "\"v1\"",
            (number < 3).then_some(1000),
        )
    });
    let package = plain("1.0", &file, &[server.address("file")]);
    let result = fetch_quick(&data, &package, server.door);
    assert!(
        matches!(
            &result,
            Err(FetchError::Cut { address, received: 3000, size: 10_000, .. })
                if *address == server.address("file")
        ),
        "{result:?}"
    );
    assert_eq!(
        have(&data, &package),
        3000,
        "the bytes the next call goes on from"
    );
    let mut first = None;
    let folder = fetch_with(
        &quick(server.door),
        &data,
        &package,
        Existing::Trust,
        &Cancel::default(),
        &mut |progress| {
            first.get_or_insert(progress);
        },
    )
    .expect("the next call");
    assert!(loaded(&folder) == file, "the fetched file");
    assert_eq!(server.starts(), [0, 1000, 2000, 3000]);
    let start = Progress {
        step: Step::Downloading,
        done: 3000,
        total: 10_000,
    };
    assert_eq!(first, Some(start));
}

/// How much of a package is here is what the fetch goes on from: an unfinished download of the
/// file it names, and nothing where the fetch would start the file over.
#[test]
fn what_is_here_is_what_the_fetch_goes_on_from() {
    let data = Scratch::new("have");
    let file = noise(10_000);
    let served = file.clone();
    let server = Server::start(move |number, request, stream| {
        send_file(
            stream,
            request,
            &served,
            "\"v1\"",
            (number < 3).then_some(1000),
        )
    });
    let package = plain("1.0", &file, &[server.address("file")]);
    assert_eq!(have(&data, &package), 0, "nothing is here yet");
    let result = fetch_quick(&data, &package, server.door);
    assert!(
        matches!(result, Err(FetchError::Cut { received: 3000, .. })),
        "{result:?}"
    );
    assert_eq!(have(&data, &package), 3000, "the unfinished download");

    let work = data.join("tools/tool/.1.0.work");
    let source = work.join("source.json");
    let kept = fs::read(&source).expect("the source");
    let edited = |key: &str, value: serde_json::Value| {
        let mut edited: serde_json::Value = serde_json::from_slice(&kept).expect("a source");
        edited[key] = value;
        fs::write(&source, serde_json::to_vec(&edited).expect("the source"))
            .expect("write the source");
    };
    edited("sha256", serde_json::json!(sha256(&noise(10_001))));
    assert_eq!(have(&data, &package), 0, "a source of another file");
    edited("size", serde_json::json!(package.size + 1));
    assert_eq!(have(&data, &package), 0, "a source of another size");
    fs::write(&source, &kept).expect("put the source back");
    fs::write(work.join("download"), noise(11_000)).expect("write beyond the size");
    assert_eq!(have(&data, &package), 0, "a file longer than the package");
    fs::remove_file(&source).expect("drop the source");
    assert_eq!(have(&data, &package), 0, "no source recorded");

    fs::write(work.join("download"), &file[..3000]).expect("write the kept bytes again");
    fs::write(&source, &kept).expect("write the source again");
    assert_eq!(have(&data, &package), 3000);
    let folder = fetch_quick(&data, &package, server.door).expect("fetch the rest");
    assert!(loaded(&folder) == file, "the fetched file");
    assert_eq!(
        have(&data, &package),
        package.size,
        "a whole version counts all of it"
    );
}

#[test]
fn a_server_that_cannot_go_on_sends_the_file_from_the_start() {
    let data = Scratch::new("no-ranges");
    let file = noise(10_000);
    let served = file.clone();
    let server = Server::start(move |number, _, stream| {
        if number == 0 {
            head(stream, "200 OK", "Content-Length: 10000\r\n")?;
            return stream.write_all(&served[..6000]);
        }
        send_whole(stream, &served)
    });
    let package = plain("1.0", &file, &[server.address("file")]);
    let folder = fetch_quick(&data, &package, server.door).expect("fetch the file");
    assert!(loaded(&folder) == file, "the fetched file");
    assert_eq!(server.starts(), [0, 6000]);
}

/// The first answer is cut in a file that is another one at the next request. Each server tells
/// that in its own way, or not at all.
#[test]
fn a_file_that_changed_meanwhile_is_loaded_from_the_start() {
    type Second = fn(&Request, &mut TcpStream, &[u8]) -> io::Result<()>;
    fn part(stream: &mut TcpStream, extra: &str, body: &[u8]) -> io::Result<()> {
        let length = body.len();
        head(
            stream,
            "206 Partial Content",
            &format!("Content-Length: {length}\r\n{extra}"),
        )?;
        stream.write_all(body)
    }
    let seconds: [(&str, Second, &[usize]); 6] = [
        (
            "the whole new file",
            |request, stream, new| send_file(stream, request, new, "\"new\"", None),
            &[0, 4000],
        ),
        (
            "a part with another tag",
            |_, stream, new| {
                let extra = "ETag: \"new\"\r\nContent-Range: bytes 4000-9999/10000\r\n";
                part(stream, extra, &new[4000..])
            },
            &[0, 4000, 0],
        ),
        (
            "a part without a tag",
            |_, stream, new| {
                let extra = "Content-Range: bytes 4000-9999/10000\r\n";
                part(stream, extra, &new[4000..])
            },
            &[0, 4000, 0],
        ),
        (
            "a part of a file of another size",
            |_, stream, new| {
                let extra = "ETag: \"old\"\r\nContent-Range: bytes 4000-9999/20000\r\n";
                part(stream, extra, &new[4000..])
            },
            &[0, 4000, 0],
        ),
        (
            "a part from another place",
            |_, stream, new| {
                let extra = "ETag: \"old\"\r\nContent-Range: bytes 1000-6999/10000\r\n";
                part(stream, extra, &new[1000..7000])
            },
            &[0, 4000, 0],
        ),
        (
            "no such part",
            |_, stream, _| head(stream, "416 Range Not Satisfiable", "Content-Length: 0\r\n"),
            &[0, 4000, 0],
        ),
    ];
    for (what, second, starts) in seconds {
        let data = Scratch::new("changed");
        let new = noise(10_000);
        let old = vec![b'o'; 10_000];
        let served = new.clone();
        let server = Server::start(move |number, request, stream| match number {
            0 => send_file(stream, request, &old, "\"old\"", Some(4000)),
            1 => second(request, stream, &served),
            _ => send_file(stream, request, &served, "\"new\"", None),
        });
        let package = plain("1.0", &new, &[server.address("file")]);
        let folder = fetch_quick(&data, &package, server.door)
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        assert!(loaded(&folder) == new, "{what}");
        assert_eq!(server.starts(), starts, "{what}");
    }
}

#[test]
fn a_wrong_download_has_a_reason_of_its_own_and_leaves_the_version_before() {
    type Answer = fn(usize, &Request, &mut TcpStream) -> io::Result<()>;
    type Expected = fn(&FetchError) -> bool;
    let data = Scratch::new("reasons");
    let before = install(&data, "2.0", b"before");
    // A port below 1024 is never handed out for port 0, so no server of the tests can take it.
    let nobody = SocketAddr::from(([127, 0, 0, 1], 1));
    let file = b"0123456789";
    let cases: [(&str, Answer, Expected, usize); 9] = [
        (
            "a larger file",
            |_, _, stream| send_whole(stream, b"0123456789a"),
            |error| {
                matches!(
                    error,
                    FetchError::WrongSize {
                        expected: 10,
                        found: Some(11),
                        ..
                    }
                )
            },
            1,
        ),
        (
            "a smaller file",
            |_, _, stream| send_whole(stream, b"012345678"),
            |error| {
                matches!(
                    error,
                    FetchError::WrongSize {
                        expected: 10,
                        found: Some(9),
                        ..
                    }
                )
            },
            1,
        ),
        (
            "an empty file",
            |_, _, stream| send_whole(stream, b""),
            |error| {
                matches!(
                    error,
                    FetchError::WrongSize {
                        expected: 10,
                        found: Some(0),
                        ..
                    }
                )
            },
            1,
        ),
        (
            "more than was said, without a size",
            |_, _, stream| send_chunked(stream, &[b"01234", b"56789", b"a"]),
            |error| {
                matches!(
                    error,
                    FetchError::WrongSize {
                        expected: 10,
                        found: None,
                        ..
                    }
                )
            },
            1,
        ),
        (
            "less than was said, without a size",
            |_, _, stream| send_chunked(stream, &[b"01234"]),
            |error| {
                matches!(
                    error,
                    FetchError::WrongSize {
                        expected: 10,
                        found: Some(5),
                        ..
                    }
                )
            },
            1,
        ),
        (
            "other content",
            |_, _, stream| send_whole(stream, b"0123456780"),
            |error| {
                matches!(error, FetchError::WrongSha256 { expected, found, .. }
                    if *expected == sha256(b"0123456789") && *found == sha256(b"0123456780"))
            },
            1,
        ),
        (
            "no such file",
            |_, _, stream| head(stream, "404 Not Found", "Content-Length: 0\r\n"),
            |error| matches!(error, FetchError::Status { status: 404, .. }),
            1,
        ),
        (
            "a line that is cut at once",
            |_, _, _| Ok(()),
            |error| {
                matches!(
                    error,
                    FetchError::Cut {
                        received: 0,
                        size: 10,
                        ..
                    }
                )
            },
            3,
        ),
        (
            "a line that is always cut at the same place",
            |_, _, stream| {
                head(stream, "200 OK", "Content-Length: 10\r\n")?;
                stream.write_all(b"0123")
            },
            |error| {
                matches!(
                    error,
                    FetchError::Cut {
                        received: 4,
                        size: 10,
                        ..
                    }
                )
            },
            3,
        ),
    ];
    for (what, answer, expected, requests) in cases {
        let server = Server::start(answer);
        let package = plain("2.0", file, &[server.address("file")]);
        let error = fetch_quick(&data, &package, server.door).expect_err(what);
        assert!(expected(&error), "{what}: {error:?}");
        assert_eq!(server.requests().len(), requests, "{what}");
        assert_untouched(&data, &before, what);
    }

    let package = plain("2.0", file, &[format!("http://{nobody}/file")]);
    let error = fetch_quick(&data, &package, nobody).expect_err("nobody listens there");
    assert!(
        matches!(error, FetchError::NoConnection { .. }),
        "{error:?}"
    );
    assert_untouched(&data, &before, "no connection");
}

#[test]
fn nothing_beyond_the_stated_size_is_written() {
    let data = Scratch::new("beyond");
    let server = Server::start(|_, _, stream| {
        head(stream, "200 OK", "Transfer-Encoding: chunked\r\n")?;
        let piece = vec![b'x'; 0x1000];
        // Goes on for ever, until the other side ends it.
        loop {
            stream.write_all(b"1000\r\n")?;
            stream.write_all(&piece)?;
            stream.write_all(b"\r\n")?;
        }
    });
    let package = plain("1.0", &[b'x'; 10_000], &[server.address("file")]);
    let part = data.join("tools/tool/.1.0.work/download");
    let mut largest = 0;
    let result = fetch_with(
        &quick(server.door),
        &data,
        &package,
        Existing::Trust,
        &Cancel::default(),
        &mut |_| largest = largest.max(fs::metadata(&part).map_or(0, |part| part.len())),
    );
    assert!(
        matches!(result, Err(FetchError::WrongSize { found: None, .. })),
        "{result:?}"
    );
    assert!(largest <= 10_000, "{largest}");
    assert_eq!(fs::metadata(&part).expect("the download").len(), 0);
}

#[test]
fn a_silent_server_counts_as_cut_after_three_tries_with_growing_pauses() {
    let pauses = [Duration::from_millis(50), Duration::from_millis(150)];
    let silent: [fn(&mut TcpStream) -> io::Result<()>; 2] = [
        |_| Ok(()),
        |stream| {
            head(stream, "200 OK", "Content-Length: 10\r\n")?;
            stream.write_all(b"0")
        },
    ];
    for begin in silent {
        let data = Scratch::new("silent");
        let server = Server::start(move |_, _, stream| {
            begin(stream)?;
            thread::sleep(Duration::from_secs(60));
            Ok(())
        });
        let package = plain("1.0", b"0123456789", &[server.address("file")]);
        let conduct = Conduct {
            silence: Duration::from_millis(300),
            pauses,
            ..quick(server.door)
        };
        let mut steps = Vec::new();
        let mut starts = Vec::new();
        let mut waits = Vec::new();
        let mut last_step = None;
        let result = fetch_with(
            &conduct,
            &data,
            &package,
            Existing::Trust,
            &Cancel::default(),
            &mut |progress| {
                if last_step != Some(progress.step) {
                    match progress.step {
                        Step::Downloading => starts.push(Instant::now()),
                        Step::Waiting => waits.push(Instant::now()),
                        Step::Checking | Step::Unpacking => {}
                    }
                    last_step = Some(progress.step);
                }
                steps.push(progress.step);
            },
        );
        assert!(matches!(result, Err(FetchError::Cut { .. })), "{result:?}");
        let requests = server.requests();
        assert_eq!(requests.len(), 3);
        assert_eq!(starts.len(), pauses.len() + 1);
        assert_eq!(waits.len(), pauses.len());
        for (index, pause) in pauses.iter().enumerate() {
            assert!(waits[index] - starts[index] >= conduct.silence);
            assert!(starts[index + 1] - waits[index] >= *pause);
        }
        steps.dedup();
        assert_eq!(
            steps,
            [
                Step::Downloading,
                Step::Waiting,
                Step::Downloading,
                Step::Waiting,
                Step::Downloading,
            ]
        );
    }
}

#[test]
fn the_released_program_is_patient_and_has_no_door() {
    let released = Conduct::RELEASED;
    assert_eq!(released.silence, Duration::from_secs(30));
    assert!(released.pauses[0] > Duration::ZERO);
    assert!(released.pauses[1] > released.pauses[0]);
    assert_eq!(released.door, None);
}

#[test]
fn a_redirect_is_followed_and_goes_on_in_the_middle() {
    let data = Scratch::new("redirect");
    let file = noise(10_000);
    let served = file.clone();
    let bodies = AtomicUsize::new(0);
    let server = Server::start(move |_, request, stream| match request.path.as_str() {
        "/file" => head(
            stream,
            "302 Found",
            "Location: /there\r\nContent-Length: 0\r\n",
        ),
        "/there" => {
            let cut = (bodies.fetch_add(1, Ordering::SeqCst) == 0).then_some(4000);
            send_file(stream, request, &served, "\"v1\"", cut)
        }
        _ => head(stream, "404 Not Found", ""),
    });
    let package = plain("1.0", &file, &[server.address("file")]);
    let folder = fetch_quick(&data, &package, server.door).expect("follow the redirect");
    assert!(loaded(&folder) == file, "the fetched file");
    assert_eq!(server.starts(), [0, 0, 4000, 4000]);
}

#[test]
fn a_redirect_without_https_is_refused_before_a_request_goes_there() {
    let data = Scratch::new("redirect-plain");
    let elsewhere = Server::of(b"file");
    let target = elsewhere.address("file");
    let server = Server::start(move |_, _, stream| {
        let location = format!("Location: {target}\r\nContent-Length: 0\r\n");
        head(stream, "302 Found", &location)
    });
    let package = plain("1.0", b"file", &[server.address("file")]);
    let result = fetch_quick(&data, &package, server.door);
    assert!(
        matches!(&result, Err(FetchError::NotHttps { address }) if *address == elsewhere.address("file")),
        "{result:?}"
    );
    assert!(elsewhere.requests().is_empty());
}

#[test]
fn a_download_without_a_pinned_hash_refuses_a_local_address_at_once_and_on_a_redirect() {
    let data = Scratch::new("redirect-local");
    let server = Server::start(|_, _, stream| {
        head(
            stream,
            "302 Found",
            "Location: https://127.0.0.1:9/file\r\nContent-Length: 0\r\n",
        )
    });
    for address in [
        server.address("file"),
        "https://127.0.0.1:9/file".to_owned(),
        "https://localhost/file".to_owned(),
        "https://10.0.0.5/file".to_owned(),
        "https://192.168.1.1/file".to_owned(),
        "https://169.254.169.254/file".to_owned(),
        "https://2130706433/file".to_owned(),
        "https://[::1]/file".to_owned(),
    ] {
        let unpinned = Unpinned {
            name: "build".to_owned(),
            version: "v1".to_owned(),
            alternate: false,
            own_source: true,
            download: Download::Single(address.clone()),
            sums: None,
            size: 4,
            archive: Archive::Zip,
        };
        let result = fetch_unpinned(
            &Conduct::through(server.door),
            &data.join("tools"),
            &unpinned,
            &Cancel::default(),
            &mut |_| {},
        );
        let refused = match &result {
            Err(FetchError::NotHttps { address }) => address.clone(),
            other => panic!("{address}: {other:?}"),
        };
        if address.starts_with("http://") {
            assert_eq!(refused, "https://127.0.0.1:9/file", "{address}");
        } else {
            let sent = reqwest::Url::parse(&address)
                .expect("an address")
                .to_string();
            assert_eq!(refused, sent, "{address}");
        }
    }
    // Only the stand-in server was asked, before its redirect led nowhere.
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn redirects_in_a_circle_end() {
    let data = Scratch::new("circle");
    let server = Server::start(|_, _, stream| {
        head(
            stream,
            "302 Found",
            "Location: /file\r\nContent-Length: 0\r\n",
        )
    });
    let package = plain("1.0", b"file", &[server.address("file")]);
    let result = fetch_quick(&data, &package, server.door);
    assert!(
        matches!(result, Err(FetchError::NoConnection { .. })),
        "{result:?}"
    );
}

#[test]
fn the_next_address_is_asked_after_each_failure_of_the_one_before() {
    let file = noise(10_000);
    let failures: [(&str, usize, &[usize]); 5] = [
        ("cut", 3, &[3000]),
        ("missing", 1, &[0]),
        ("larger", 1, &[0]),
        ("other", 1, &[0]),
        ("nowhere", 0, &[0]),
    ];
    for (first, tries, starts) in failures {
        let data = Scratch::new("addresses");
        let served = file.clone();
        let server = Server::start(move |_, request, stream| match request.path.as_str() {
            "/cut" => send_file(stream, request, &served, "\"v1\"", Some(1000)),
            "/larger" => send_whole(stream, &[served.as_slice(), b"more"].concat()),
            "/other" => send_whole(stream, &vec![b'x'; 10_000]),
            "/good" => send_file(stream, request, &served, "\"good\"", None),
            _ => head(stream, "404 Not Found", "Content-Length: 0\r\n"),
        });
        let first_address = match first {
            "nowhere" => "ftp://127.0.0.1/file".to_owned(),
            _ => server.address(first),
        };
        let package = plain("1.0", &file, &[first_address, server.address("good")]);
        let folder = fetch_quick(&data, &package, server.door)
            .unwrap_or_else(|error| panic!("{first}: {error}"));
        assert!(loaded(&folder) == file, "{first}");
        let (before, good): (Vec<_>, Vec<_>) = server
            .requests()
            .into_iter()
            .partition(|request| request.path != "/good");
        assert_eq!(before.len(), tries, "{first}");
        let good: Vec<usize> = good.iter().map(|r| r.from.unwrap_or(0)).collect();
        assert_eq!(good, starts, "{first}");
    }
}

#[test]
fn bytes_of_two_addresses_make_a_file_only_when_the_sha256_is_right() {
    let data = Scratch::new("two-sources");
    let file = noise(10_000);
    let served = file.clone();
    let server = Server::start(move |_, request, stream| match request.path.as_str() {
        "/bad" => send_file(stream, request, &vec![b'x'; 10_000], "\"v1\"", Some(1000)),
        _ => send_file(stream, request, &served, "\"v1\"", None),
    });
    let package = plain(
        "1.0",
        &file,
        &[server.address("bad"), server.address("good")],
    );
    let folder = fetch_quick(&data, &package, server.door).expect("fetch the file");
    assert!(loaded(&folder) == file, "the fetched file");
    let requests = server.requests();
    let of_the_good: Vec<_> = requests.iter().filter(|r| r.path == "/good").collect();
    assert_eq!(of_the_good.len(), 2);
    assert_eq!(of_the_good[0].from, Some(3000));
    // The tag of another address says nothing here.
    assert_eq!(of_the_good[0].if_range, None);
    assert_eq!(of_the_good[1].from, None);
}

#[test]
fn the_reason_of_the_last_address_comes_back_and_a_cancel_ends_the_row() {
    let data = Scratch::new("last-reason");
    let server = Server::start(|_, request, stream| match request.path.as_str() {
        "/other" => send_whole(stream, b"0123456780"),
        _ => head(stream, "503 Service Unavailable", "Content-Length: 0\r\n"),
    });
    let (other, down) = (server.address("other"), server.address("down"));
    let package = plain("1.0", b"0123456789", &[other.clone(), down.clone()]);
    let result = fetch_quick(&data, &package, server.door);
    assert!(
        matches!(&result, Err(FetchError::Status { address, status: 503 }) if *address == down),
        "{result:?}"
    );
    let package = plain("1.0", b"0123456789", &[down, other.clone()]);
    let result = fetch_quick(&data, &package, server.door);
    assert!(
        matches!(&result, Err(FetchError::WrongSha256 { address, .. }) if *address == other),
        "{result:?}"
    );

    let cancel = Cancel::default();
    let asked = cancel.clone();
    let server = Server::start(move |_, _, _| {
        asked.cancel();
        Ok(())
    });
    let addresses = [server.address("first"), server.address("second")];
    let package = plain("1.0", b"0123456789", &addresses);
    let result = fetch_with(
        &quick(server.door),
        &data,
        &package,
        Existing::Trust,
        &cancel,
        &mut |_| {},
    );
    assert!(matches!(result, Err(FetchError::Cancelled)), "{result:?}");
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn a_request_says_nothing_about_this_computer() {
    let data = Scratch::new("plain-request");
    let server = Server::of(b"file");
    let package = plain("1.0", b"file", &[server.address("file")]);
    fetch_quick(&data, &package, server.door).expect("fetch the file");
    let request = server.requests()[0].all.to_ascii_lowercase();
    let mut lines: Vec<&str> = request.lines().collect();
    lines.sort_unstable();
    let host = format!("host: {}", server.door);
    assert_eq!(
        lines,
        [
            "accept-encoding: identity",
            "accept: */*",
            "get /file http/1.1",
            &host
        ]
    );
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().unix_permissions(0o644);
    for (name, bytes) in entries {
        archive.start_file(*name, options).expect("pack a file");
        archive.write_all(bytes).expect("write the file");
    }
    archive.finish().expect("end the archive").into_inner()
}

/// A proxy at a local name on this computer.
fn local_proxy(server: &Server, bypass: Option<&str>) -> Proxy {
    Proxy::by_hand(&format!("http://localhost:{}", server.door.port()), bypass)
}

#[test]
fn a_download_through_a_proxy_named_locally_goes_through_it() {
    let archive = zip_of(&[("bin/run.exe", b"MZ")]);
    for own_source in [false, true] {
        let data = Scratch::new("proxy");
        let target = Server::of(&archive);
        let proxy = Server::of(&archive);
        let unpinned = Unpinned {
            name: "build".to_owned(),
            version: "v1".to_owned(),
            alternate: false,
            own_source,
            download: Download::Single(target.address("file")),
            sums: None,
            size: archive.len() as u64,
            archive: Archive::Zip,
        };
        let conduct = Conduct {
            proxy: Some(local_proxy(&proxy, None)),
            ..quick(target.door)
        };
        let (folder, _) = fetch_unpinned(
            &conduct,
            &data.join("tools"),
            &unpinned,
            &Cancel::default(),
            &mut |_| {},
        )
        .unwrap_or_else(|error| panic!("own_source {own_source}: {error}"));
        assert_eq!(
            fs::read(folder.join("bin/run.exe")).expect("the program"),
            b"MZ",
            "{own_source}"
        );
        let asked = proxy.requests();
        assert_eq!(asked.len(), 1, "{own_source}: {asked:?}");
        assert!(
            asked[0].all.starts_with("GET http://"),
            "{own_source}: {:?}",
            asked[0].all
        );
        assert!(
            target.requests().is_empty(),
            "{own_source}: the stand-in server was not asked"
        );
    }
}

#[test]
fn a_links_download_behind_a_proxy_judges_its_host_before_the_request() {
    let archive = zip_of(&[("bin/run.exe", b"MZ")]);
    let target = Server::of(&archive);
    let proxy =
        Server::start(|_, _, stream| head(stream, "502 Bad Gateway", "Content-Length: 0\r\n"));
    let conduct = Conduct {
        proxy: Some(local_proxy(&proxy, None)),
        ..quick(target.door)
    };
    // A local name or address in the link is refused before the request; the proxy is not asked.
    for address in [
        "https://localhost/file",
        "https://127.0.0.1:9/file",
        "https://10.0.0.5/file",
        "https://100.64.0.1/file",
        "https://[::1]/file",
        "https://0x7f000001/file",
    ] {
        let data = Scratch::new("proxy-local");
        let unpinned = Unpinned {
            name: "larp".to_owned(),
            version: "v1".to_owned(),
            alternate: false,
            own_source: true,
            download: Download::Single(address.to_owned()),
            sums: None,
            size: 1,
            archive: Archive::Zip,
        };
        let result = fetch_unpinned(
            &conduct,
            &data.join("tools"),
            &unpinned,
            &Cancel::default(),
            &mut |_| {},
        );
        let sent = reqwest::Url::parse(address)
            .expect("an address")
            .to_string();
        assert!(
            matches!(&result, Err(FetchError::NotHttps { address: refused }) if *refused == sent),
            "{address}: {result:?}"
        );
    }
    assert!(proxy.requests().is_empty(), "no request went to the proxy");
    // A redirect to a local address is refused before the second request.
    let redirect = Server::start(|_, _, stream| {
        head(
            stream,
            "302 Found",
            "Location: https://127.0.0.1:9/file\r\nContent-Length: 0\r\n",
        )
    });
    let redirected = Conduct {
        proxy: Some(local_proxy(&redirect, None)),
        ..quick(target.door)
    };
    let data = Scratch::new("proxy-redirect");
    let unpinned = Unpinned {
        name: "larp".to_owned(),
        version: "v1".to_owned(),
        alternate: false,
        own_source: true,
        download: Download::Single(target.address("file")),
        sums: None,
        size: archive.len() as u64,
        archive: Archive::Zip,
    };
    let result = fetch_unpinned(
        &redirected,
        &data.join("tools"),
        &unpinned,
        &Cancel::default(),
        &mut |_| {},
    );
    assert!(
        matches!(&result, Err(FetchError::NotHttps { address }) if address == "https://127.0.0.1:9/file"),
        "{result:?}"
    );
    assert_eq!(
        redirect.requests().len(),
        1,
        "only the redirecting request went out"
    );
    // A name this computer cannot resolve goes on: only the proxy behind may know it.
    let data = Scratch::new("proxy-name");
    let unpinned = Unpinned {
        name: "larp".to_owned(),
        version: "v1".to_owned(),
        alternate: false,
        own_source: true,
        download: Download::Single("https://larp.invalid/file".to_owned()),
        sums: None,
        size: 1,
        archive: Archive::Zip,
    };
    let result = fetch_unpinned(
        &conduct,
        &data.join("tools"),
        &unpinned,
        &Cancel::default(),
        &mut |_| {},
    );
    assert!(result.is_err(), "{result:?}");
    let asked = proxy.requests();
    // Each try of the download asks the proxy once.
    assert!(
        !asked.is_empty()
            && asked
                .iter()
                .all(|request| request.all.starts_with("CONNECT larp.invalid:443 ")),
        "{asked:?}"
    );
    // A host that NO_PROXY sends straight reaches the stand-in server, not the proxy.
    let proxy = Server::of(&archive);
    let direct = Conduct {
        proxy: Some(local_proxy(&proxy, Some("127.0.0.1"))),
        ..quick(target.door)
    };
    let data = Scratch::new("proxy-bypass");
    let unpinned = Unpinned {
        name: "larp".to_owned(),
        version: "v1".to_owned(),
        alternate: false,
        own_source: true,
        download: Download::Single(target.address("file")),
        sums: None,
        size: archive.len() as u64,
        archive: Archive::Zip,
    };
    fetch_unpinned(
        &direct,
        &data.join("tools"),
        &unpinned,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("straight to the server");
    assert!(proxy.requests().is_empty(), "NO_PROXY bypassed the proxy");
    assert_eq!(target.requests().len(), 1);
}

#[test]
fn a_proxys_link_host_is_judged_locally_before_the_request() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    let refuses = |host: &str, addresses: Option<Vec<SocketAddr>>| {
        let found = addresses.ok_or_else(|| io::Error::other("no such name"));
        runtime.block_on(refuses_host_when(host, std::future::ready(found)))
    };
    let local = SocketAddr::from(([127, 0, 0, 1], 443));
    let private = SocketAddr::from(([10, 1, 2, 3], 443));
    let public = SocketAddr::from(([8, 8, 8, 8], 443));
    assert!(refuses("forge.example", Some(vec![local])));
    assert!(refuses("forge.example", Some(vec![private])));
    // One local address is enough, wherever it stands: the proxy picks which one it takes.
    assert!(refuses("forge.example", Some(vec![local, public])));
    assert!(refuses("forge.example", Some(vec![public, private])));
    assert!(!refuses("forge.example", Some(vec![public])));
    assert!(!refuses("forge.example", None));
    assert!(refuses("localhost", None));
    assert!(refuses("127.0.0.1", None));
    assert!(refuses("100.64.0.1", None));
    assert!(!refuses("198.18.0.1", None));
    assert!(runtime.block_on(refuses_host("localhost")));
}

/// The resolver's refusal of a local host carries the words the release lookup tells apart from a
/// network that is down.
#[test]
fn the_resolvers_refusal_of_a_local_host_names_this_computer_or_a_private_network() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    let resolver = PublicResolver::behind(None);
    let name = "localhost".parse::<reqwest::dns::Name>().expect("a name");
    let Err(error) = runtime.block_on(reqwest::dns::Resolve::resolve(&resolver, name)) else {
        panic!("a local host was resolved");
    };
    assert!(error.to_string().contains(PRIVATE_NETWORK), "{error}");
}

/// The resolver lets a proxy's host be a local one only under the name read here, and it is asked
/// for the name as the address spells it.
#[test]
fn a_proxys_host_is_read_from_every_address_a_proxy_can_have() {
    for (address, host) in [
        ("proxy.lan:3128", Some("proxy.lan")),
        ("http://proxy.lan:3128", Some("proxy.lan")),
        ("https://Proxy.LAN", Some("Proxy.LAN")),
        ("socks5h://proxy.lan:1080/", Some("proxy.lan")),
        ("user:pass@proxy.lan:3128", Some("proxy.lan")),
        ("http://user:p%40ss@proxy.lan:3128/", Some("proxy.lan")),
        // An address reqwest passes over names a host too many, which changes nothing.
        ("socks://proxy.lan:1080/", Some("proxy.lan")),
        ("proxy.lan:3128/", Some("proxy.lan")),
        ("", None),
    ] {
        assert_eq!(Proxy::host_of(address), host, "{address:?}");
    }
}
