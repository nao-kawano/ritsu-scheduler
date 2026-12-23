// Copyright 2026 Naoyuki Kawano
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
// =============================================================================
#[cfg(test)]
use super::*;

use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

struct MockResponse {
    response: Message,
    delay_sec: f64,
    auto_id: bool,
    immediate_followup: bool,
}

impl MockResponse {
    fn new(mtype: MessageType, delay_sec: f64) -> Self {
        MockResponse {
            response: Message::new(mtype, 0, 0, None).unwrap(),
            delay_sec,
            auto_id: true,
            immediate_followup: false,
        }
    }

    fn new_with_id(mtype: MessageType, mid: u8, cid: u16, delay_sec: f64) -> Self {
        MockResponse {
            response: Message::new(mtype, mid, cid, None).unwrap(),
            delay_sec,
            auto_id: false,
            immediate_followup: false,
        }
    }

    fn new_with_id_followup(mtype: MessageType, mid: u8, cid: u16, delay_sec: f64) -> Self {
        MockResponse {
            response: Message::new(mtype, mid, cid, None).unwrap(),
            delay_sec,
            auto_id: false,
            immediate_followup: true,
        }
    }
}

fn start_mock_server(
    sock: UdpSocket,
    mut responses: Vec<MockResponse>,
    received: &Arc<Mutex<Vec<Message>>>,
) -> JoinHandle<()> {
    sock.set_read_timeout(Some(time::Duration::from_millis(100)))
        .expect("MockServer Failed to set read timeout");
    let received_clone = received.clone();

    // launch server thread.
    let handle = thread::spawn(move || {
        println!("MockServer started with {} response", responses.len());
        let mut buf = [0u8; MESSAGE_LEN_MAX];
        let mut seq = 0;
        // send response based on pre-defined params.
        while seq < responses.len() {
            match sock.recv_from(&mut buf) {
                Ok((size, addr)) => {
                    // parse request.
                    let message = Message::from_str(str::from_utf8(&buf[..size]).unwrap()).unwrap();
                    let req_mid = message.mid;
                    let req_cid = message.cid;
                    println!("MockServer recv {:?}", message);
                    // store request.
                    {
                        let mut received_clone = received_clone.lock().unwrap();
                        received_clone.push(message);
                    }
                    // response.
                    loop {
                        if let Some(r) = responses.get_mut(seq) {
                            // delay for response.
                            if r.delay_sec > 0.0 {
                                println!("MockServer delay {} sec", r.delay_sec);
                                std::thread::sleep(time::Duration::from_secs_f64(r.delay_sec));
                            }
                            // send.
                            if r.auto_id {
                                r.response.mid = req_mid;
                                r.response.cid = req_cid;
                            }
                            let _ = sock.send_to(r.response.to_str().unwrap().as_bytes(), addr);
                            println!("MockServer respond {:?}", r.response);

                            let followup = r.immediate_followup;
                            seq += 1;
                            if followup && seq < responses.len() {
                                println!("MockServer immediate followup");
                                continue; // next response without recv.
                            }
                        }
                        break;
                    }
                }
                Err(e) => {
                    println!("MockServer recv error {}", e);
                    break;
                }
            }
        }
        // collect remaining request, such as retransmission.
        match sock.set_nonblocking(true) {
            Ok(_) => {
                loop {
                    match sock.recv_from(&mut buf) {
                        Ok((size, _addr)) => {
                            // parse request.
                            let message =
                                Message::from_str(str::from_utf8(&buf[..size]).unwrap()).unwrap();
                            println!("MockServer recv remaining {:?}", message);
                            {
                                let mut received_clone = received_clone.lock().unwrap();
                                received_clone.push(message);
                            }
                            continue; // keep reading until the buffer is empty.
                        }
                        Err(_) => {
                            break; // buffer is empty or error.
                        }
                    }
                }
                let _ = sock.set_nonblocking(false);
            }
            Err(_) => {
                // do nothing.
            }
        }
        println!(
            "MockServer exit with {} request",
            received_clone.lock().unwrap().len()
        );
    });

    return handle;
}

fn init_test_logger() {
    let _ = flexi_logger::Logger::try_with_str("trace")
        .unwrap()
        .log_to_stderr()
        .write_mode(flexi_logger::WriteMode::SupportCapture)
        .start();
}

#[test]
fn test_join() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let ret = client.join();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret, true);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, true);
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[0].get_extra("version").unwrap(), "1");
    }
}

#[test]
fn test_join_retry_ok() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_join = 0.030;

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, client.config.retry_sec_join + 0.030),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let ret = client.join();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret, true);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, true);
    {
        let requests = requests.lock().unwrap();
        assert!(requests.len() > 1);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Join);
    }
}

#[test]
fn test_join_retry_ng() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_join = 0.030;

    // setup condition.
    let retry_count: u32 = client.config.retry_count_join;
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(
            MessageType::Joined,
            // Add a margin of 0.100s to ensure mock responds after client exhausts all retries.
            client.config.retry_sec_join * (retry_count as f64 + 1.0) + 0.100,
        ),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let ret = client.join();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret, false);
    assert_eq!(client.connected, false);
    assert_eq!(client.startup, true);
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), (1 + retry_count) as usize);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Join);
        assert_eq!(requests.last().unwrap().mtype, MessageType::Join);
    }
}

#[test]
fn test_join_precond() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let ret = client.join(); // check already connected.
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret, true);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, true);
}

#[test]
fn test_ready_startup() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_ready_startup = 0.1;
    client.config.retry_count_ready_startup = 2;

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready.
        MockResponse::new(
            MessageType::Start,
            client.config.retry_sec_ready_startup / 2.0,
        ),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let ret = client.wait_next();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret.mtype, MessageType::Start);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Ready);
    }
}

#[test]
fn test_ready_startup_retry_ok() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_ready_startup = 0.1;
    client.config.retry_count_ready_startup = 2;

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready.
        MockResponse::new(
            MessageType::Start,
            client.config.retry_sec_ready_startup + 0.030,
        ),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let ret = client.wait_next();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret.mtype, MessageType::Start);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
    {
        let requests = requests.lock().unwrap();
        assert!(requests.len() > 2);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Ready);
        assert_eq!(requests[2].mtype, MessageType::Ready);
    }
}

#[test]
fn test_ready_startup_retry_ng() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_ready_startup = 0.1;
    client.config.retry_count_ready_startup = 2;

    // setup condition.
    let retry_count: u32 = client.config.retry_count_ready_startup;
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready.
        MockResponse::new(
            MessageType::Start,
            // Add a margin of 0.100s to ensure mock responds after client exhausts all retries.
            client.config.retry_sec_ready_startup * (retry_count as f64 + 1.0) + 0.100,
        ),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let ret = client.wait_next();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret.mtype, MessageType::Error);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), (2 + retry_count) as usize);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Ready);
        assert_eq!(requests.last().unwrap().mtype, MessageType::Ready);
    }
}

#[test]
#[should_panic]
fn test_ready_startup_precond() {
    init_test_logger();

    // create objects.
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", 7878, 0, 0.1, 1.0);
    client.config.retry_sec_ready_startup = 0.1;
    client.config.retry_count_ready_startup = 2;

    // setup condition.
    // do nothing.

    // do.
    let _ = client.wait_next(); // without join.
    // check result.
    // should panic.
}

#[test]
fn test_ready() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_ready_startup = 0.1;
    client.config.retry_count_ready_startup = 2;

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready.
        MockResponse::new(MessageType::Start, 0.0),
        // Done.
        MockResponse::new(MessageType::Ok, 0.0),
        // Ready.
        MockResponse::new(MessageType::Start, client.config.retry_sec_ready / 2.0),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let _ = client.wait_next();
    let _ = client.notify_done();
    let ret = client.wait_next();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret.mtype, MessageType::Start);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Ready);
        assert_eq!(requests[2].mtype, MessageType::Done);
        assert_eq!(requests[3].mtype, MessageType::Ready);
    }
}

#[test]
fn test_ready_retry_ok() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_ready_startup = 0.1;
    client.config.retry_count_ready_startup = 2;

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready.
        MockResponse::new(MessageType::Start, 0.0),
        // Done.
        MockResponse::new(MessageType::Ok, 0.0),
        // Ready.
        MockResponse::new(MessageType::Start, client.config.retry_sec_ready + 0.030),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let _ = client.wait_next();
    let _ = client.notify_done();
    let ret = client.wait_next();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret.mtype, MessageType::Start);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
    {
        let requests = requests.lock().unwrap();
        assert!(requests.len() > 4);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Ready);
        assert_eq!(requests[2].mtype, MessageType::Done);
        assert_eq!(requests[3].mtype, MessageType::Ready);
        assert_eq!(requests[4].mtype, MessageType::Ready);
    }
}

#[test]
fn test_ready_retry_ng() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_ready_startup = 0.1;
    client.config.retry_count_ready_startup = 2;

    // setup condition.
    let retry_count: u32 = client.config.retry_count_ready;
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready.
        MockResponse::new(MessageType::Start, 0.0),
        // Done.
        MockResponse::new(MessageType::Ok, 0.0),
        // Ready.
        MockResponse::new(
            MessageType::Start,
            // Add a margin of 0.100s to ensure mock responds after client exhausts all retries.
            client.config.retry_sec_ready * (retry_count as f64 + 1.0) + 0.100,
        ),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let _ = client.wait_next();
    let _ = client.notify_done();
    let ret = client.wait_next();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret.mtype, MessageType::Error);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), (4 + retry_count) as usize);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Ready);
        assert_eq!(requests[2].mtype, MessageType::Done);
        assert_eq!(requests[3].mtype, MessageType::Ready);
        assert_eq!(requests[4].mtype, MessageType::Ready);
        assert_eq!(requests.last().unwrap().mtype, MessageType::Ready);
    }
}

#[test]
fn test_ready_skip() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready -> Skip.
        MockResponse::new(MessageType::Skip, 0.0),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let ret = client.wait_next();
    let _ = mock_handle.join();

    // check result.
    assert_eq!(ret.mtype, MessageType::Skip);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
}

#[test]
fn test_ready_late() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready -> Late.
        MockResponse::new(MessageType::Late, 0.0),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let ret = client.wait_next();
    let _ = mock_handle.join();

    // check result.
    assert_eq!(ret.mtype, MessageType::Late);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
}

#[test]
fn test_ready_error() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready -> Error.
        MockResponse::new(MessageType::Error, 0.0),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let ret = client.wait_next();
    let _ = mock_handle.join();

    // check result.
    assert_eq!(ret.mtype, MessageType::Error);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
}

#[test]
fn test_done() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready.
        MockResponse::new(MessageType::Start, 0.0),
        // Done.
        MockResponse::new(MessageType::Ok, 0.0),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let _ = client.wait_next();
    let ret = client.notify_done();
    let _ = mock_handle.join();

    // check result.
    assert_eq!(ret.mtype, MessageType::Ok);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
}

#[test]
fn test_ready_mid_mismatch() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_ready = 0.1;
    client.config.retry_count_ready = 2;

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready -> Mismatch MID, then immediate followup.
        MockResponse::new_with_id_followup(MessageType::Start, 9, 0, 0.0), // mid 9 instead of 2
        // Ready -> Correct MID.
        MockResponse::new_with_id(MessageType::Start, 2, 0, 0.0), // mid 2
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let ret = client.wait_next();
    let _ = mock_handle.join();

    // check result.
    assert_eq!(ret.mtype, MessageType::Start);
    {
        let requests = requests.lock().unwrap();
        // Join + Ready(only 1 attempt, even after mismatch because it should keep waiting)
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Ready);
        assert_eq!(requests[1].mid, 2);
    }
}

#[test]
fn test_ready_cid_mismatch() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 10, 0.1, 1.0);
    client.config.retry_sec_ready = 0.1;
    client.config.retry_count_ready = 2;

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready -> Mismatch CID (99 instead of 10), then immediate followup.
        MockResponse::new_with_id_followup(MessageType::Start, 2, 99, 0.0),
        // Ready -> Correct MID and CID.
        MockResponse::new_with_id(MessageType::Start, 2, 10, 0.0),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let ret = client.wait_next();
    let _ = mock_handle.join();

    // check result.
    assert_eq!(ret.mtype, MessageType::Start);
    {
        let requests = requests.lock().unwrap();
        // Join + Ready(only 1 attempt, even after mismatch because it should keep waiting)
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Ready);
        assert_eq!(requests[1].mid, 2);
        assert_eq!(requests[1].cid, 10);
    }
}

#[test]
fn test_done_retry_ng() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_done = 0.030;

    // setup condition.
    let retry_count: u32 = client.config.retry_count_done;
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Ready.
        MockResponse::new(MessageType::Start, 0.0),
        // Done.
        MockResponse::new(
            MessageType::Ok,
            // Add a margin of 0.100s to ensure mock responds after client exhausts all retries.
            client.config.retry_sec_done * (retry_count as f64 + 1.0) + 0.100,
        ),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    let _ = client.wait_next();
    let ret = client.notify_done();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(ret.mtype, MessageType::Error);
    assert_eq!(client.connected, true);
    assert_eq!(client.startup, false);
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), (3 + retry_count) as usize);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Ready);
        assert_eq!(requests[2].mtype, MessageType::Done);
        assert_eq!(requests[3].mtype, MessageType::Done);
        assert_eq!(requests.last().unwrap().mtype, MessageType::Done);
    }
}

#[test]
#[should_panic]
fn test_done_precond() {
    init_test_logger();

    // create objects.
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", 7878, 0, 0.1, 1.0);

    // setup condition.
    // do nothing.

    // do.
    let _ = client.notify_done();
    // check result.
    // should panic.
}

#[test]
fn test_exit() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Exit.
        MockResponse::new(MessageType::Ok, client.config.retry_sec_exit / 2.0),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    client.exit();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(client.connected, false);
    assert_eq!(client.startup, true);
    assert_eq!(client.sock.is_none(), true);
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Exit);
    }
}

#[test]
fn test_exit_retry_ok() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_exit = 0.030;

    // setup condition.
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Exit.
        MockResponse::new(MessageType::Ok, client.config.retry_sec_exit + 0.030),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    client.exit();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(client.connected, false);
    assert_eq!(client.startup, true);
    assert_eq!(client.sock.is_none(), true);
    {
        let requests = requests.lock().unwrap();
        assert!(requests.len() > 1);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Exit);
        assert_eq!(requests[2].mtype, MessageType::Exit);
    }
}

#[test]
fn test_exit_retry_ng() {
    init_test_logger();

    // create objects.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", port, 0, 0.1, 1.0);
    client.config.retry_sec_exit = 0.030;

    // setup condition.
    let retry_count: u32 = client.config.retry_count_exit;
    let responses: Vec<MockResponse> = vec![
        // Join.
        MockResponse::new(MessageType::Joined, 0.0),
        // Exit.
        MockResponse::new(
            MessageType::Ok,
            // Add a margin of 0.100s to ensure mock responds after client exhausts all retries.
            client.config.retry_sec_exit * (retry_count as f64 + 1.0) + 0.100,
        ),
    ];
    let requests: Arc<Mutex<Vec<Message>>> = Arc::new(Mutex::new(vec![]));
    let mock_handle = start_mock_server(sock, responses, &requests);

    // do.
    let _ = client.join();
    client.exit();
    let _ = mock_handle.join();
    // check result.
    assert_eq!(client.connected, false);
    assert_eq!(client.startup, true);
    assert_eq!(client.sock.is_none(), true);
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), (2 + retry_count) as usize);
        assert_eq!(requests[0].mtype, MessageType::Join);
        assert_eq!(requests[1].mtype, MessageType::Exit);
        assert_eq!(requests[2].mtype, MessageType::Exit);
        assert_eq!(requests.last().unwrap().mtype, MessageType::Exit);
    }
}

#[test]
fn test_exit_precond() {
    init_test_logger();

    // create objects.
    let mut client: RitsuClient = RitsuClient::new("127.0.0.1", 7878, 0, 0.1, 1.0);

    // setup condition.
    // do nothing.

    // do.
    client.exit(); // without join.
    // check result.
    assert_eq!(client.connected, false);
    assert_eq!(client.startup, true);
    assert_eq!(client.sock.is_none(), true);
}
