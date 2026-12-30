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

use crate::MessageType;

/// Builds a valid message whose encoded string representation has the exact target length.
fn make_message_of_len(target_len: usize) -> Message {
    let prefix_len = "READY@1:001,k=".len();
    assert!(target_len >= prefix_len);
    let value = "x".repeat(target_len - prefix_len);
    Message::new(MessageType::Ready, 1, 1, Some(vec![("k".to_string(), value)])).unwrap()
}

/* -------------------------------------------------------------------------- */

#[test]
fn test_encode_frame_no_extras() {
    let msg = Message::new(MessageType::Ready, 0, 12, None).unwrap();
    assert_eq!(encode_frame(&msg).unwrap(), "READY@0:012\n");
}

#[test]
fn test_encode_frame_with_extras() {
    let msg = Message::new(
        MessageType::Join,
        1,
        1,
        Some(vec![("version".to_string(), "1".to_string())]),
    )
    .unwrap();
    assert_eq!(encode_frame(&msg).unwrap(), "JOIN@1:001,version=1\n");
}

#[test]
fn test_encode_frame_exact_max_len() {
    let msg = make_message_of_len(MESSAGE_LEN_MAX);
    let frame = encode_frame(&msg).unwrap();
    assert_eq!(frame.len(), FRAME_LEN_MAX);
    assert!(frame.ends_with('\n'));
}

#[test]
fn test_encode_frame_errors() {
    let invalid_mid = Message {
        mtype: MessageType::Exit,
        mid: 10,
        cid: 1,
        extras: vec![],
    };
    assert_eq!(
        encode_frame(&invalid_mid),
        Err(FrameError::Parse(ParseError::InvalidMessageId))
    );

    let invalid_cid = Message {
        mtype: MessageType::Exit,
        mid: 1,
        cid: 1000,
        extras: vec![],
    };
    assert_eq!(
        encode_frame(&invalid_cid),
        Err(FrameError::Parse(ParseError::InvalidClientId))
    );

    let too_long = make_message_of_len(MESSAGE_LEN_MAX + 1);
    assert_eq!(
        encode_frame(&too_long),
        Err(FrameError::Parse(ParseError::MessageTooLong))
    );

    let with_cr = Message::new(
        MessageType::Join,
        1,
        1,
        Some(vec![("k".to_string(), "v\r".to_string())]),
    )
    .unwrap();
    assert_eq!(
        encode_frame(&with_cr),
        Err(FrameError::Parse(ParseError::InvalidCharacter))
    );

    let with_lf = Message::new(
        MessageType::Join,
        1,
        1,
        Some(vec![("k\n".to_string(), "v".to_string())]),
    )
    .unwrap();
    assert_eq!(
        encode_frame(&with_lf),
        Err(FrameError::Parse(ParseError::InvalidCharacter))
    );
}

/* -------------------------------------------------------------------------- */

#[test]
fn test_decode_step_empty_input() {
    let mut decoder = StreamDecoder::default();
    assert_eq!(decoder.decode_step(&[]), (0, Ok(DecodeStatus::Incomplete)));
}

#[test]
fn test_decode_step_complete_single_frame() {
    let mut decoder = StreamDecoder::new();

    let raw_simple = b"READY@2:005\n";
    let expected_simple = Message::new(MessageType::Ready, 2, 5, None).unwrap();
    assert_eq!(
        decoder.decode_step(raw_simple),
        (raw_simple.len(), Ok(DecodeStatus::Message(expected_simple)))
    );

    let raw_extras = b"JOIN@1:001,version=1\n";
    let expected_extras = Message::new(
        MessageType::Join,
        1,
        1,
        Some(vec![("version".to_string(), "1".to_string())]),
    )
    .unwrap();
    assert_eq!(
        decoder.decode_step(raw_extras),
        (raw_extras.len(), Ok(DecodeStatus::Message(expected_extras)))
    );
}

#[test]
fn test_decode_step_partial_byte_by_byte() {
    let mut decoder = StreamDecoder::new();
    let expected = Message::new(
        MessageType::Start,
        3,
        7,
        Some(vec![("cycle".to_string(), "42".to_string())]),
    )
    .unwrap();
    let frame = encode_frame(&expected).unwrap();
    let bytes = frame.as_bytes();

    for (idx, byte) in bytes.iter().enumerate() {
        let (consumed, status) = decoder.decode_step(std::slice::from_ref(byte));
        assert_eq!(consumed, 1);
        if idx + 1 < bytes.len() {
            assert_eq!(status, Ok(DecodeStatus::Incomplete));
        } else {
            assert_eq!(status, Ok(DecodeStatus::Message(expected.clone())));
        }
    }
}

#[test]
fn test_decode_step_partial_multi_chunk() {
    let mut decoder = StreamDecoder::new();
    let expected = Message::new(
        MessageType::Join,
        1,
        1,
        Some(vec![("version".to_string(), "1".to_string())]),
    )
    .unwrap();

    let c1 = b"JOIN@";
    assert_eq!(decoder.decode_step(c1), (c1.len(), Ok(DecodeStatus::Incomplete)));

    let c2 = b"1:001,ver";
    assert_eq!(decoder.decode_step(c2), (c2.len(), Ok(DecodeStatus::Incomplete)));

    let c3 = b"sion=1";
    assert_eq!(decoder.decode_step(c3), (c3.len(), Ok(DecodeStatus::Incomplete)));

    assert_eq!(
        decoder.decode_step(b"\n"),
        (1, Ok(DecodeStatus::Message(expected)))
    );
}

#[test]
fn test_decode_step_coalesced_multiple_frames() {
    let mut decoder = StreamDecoder::new();
    let first = Message::new(MessageType::Ready, 1, 1, None).unwrap();
    let second = Message::new(
        MessageType::Done,
        2,
        1,
        Some(vec![("cycle".to_string(), "10".to_string())]),
    )
    .unwrap();
    let first_bytes = encode_frame(&first).unwrap();
    let second_bytes = encode_frame(&second).unwrap();
    let combined = format!("{first_bytes}{second_bytes}");

    let (consumed1, status1) = decoder.decode_step(combined.as_bytes());
    assert_eq!(consumed1, first_bytes.len());
    assert_eq!(status1, Ok(DecodeStatus::Message(first)));

    let (consumed2, status2) = decoder.decode_step(&combined.as_bytes()[consumed1..]);
    assert_eq!(consumed2, second_bytes.len());
    assert_eq!(status2, Ok(DecodeStatus::Message(second)));
}

#[test]
fn test_decode_step_coalesced_with_next_prefix() {
    let mut decoder = StreamDecoder::new();
    let first = Message::new(MessageType::Ok, 1, 2, None).unwrap();
    let second = Message::new(MessageType::Ready, 2, 2, None).unwrap();

    let chunk1 = b"OK@1:002\nREADY@2";
    let (consumed1, status1) = decoder.decode_step(chunk1);
    assert_eq!(consumed1, b"OK@1:002\n".len());
    assert_eq!(status1, Ok(DecodeStatus::Message(first)));

    let rest1 = &chunk1[consumed1..];
    let (consumed2, status2) = decoder.decode_step(rest1);
    assert_eq!(consumed2, rest1.len());
    assert_eq!(status2, Ok(DecodeStatus::Incomplete));

    let chunk2 = b":002\n";
    let (consumed3, status3) = decoder.decode_step(chunk2);
    assert_eq!(consumed3, chunk2.len());
    assert_eq!(status3, Ok(DecodeStatus::Message(second)));
}

#[test]
fn test_decode_step_max_length_boundaries() {
    let max_msg = make_message_of_len(MESSAGE_LEN_MAX);
    let max_frame = encode_frame(&max_msg).unwrap();
    assert_eq!(max_frame.len(), FRAME_LEN_MAX);

    // Full 513-byte frame in a single read.
    let mut decoder = StreamDecoder::new();
    assert_eq!(
        decoder.decode_step(max_frame.as_bytes()),
        (FRAME_LEN_MAX, Ok(DecodeStatus::Message(max_msg.clone())))
    );

    // Split right before the delimiter (512 bytes, then LF).
    let payload = &max_frame.as_bytes()[..MESSAGE_LEN_MAX];
    assert_eq!(
        decoder.decode_step(payload),
        (MESSAGE_LEN_MAX, Ok(DecodeStatus::Incomplete))
    );
    assert_eq!(
        decoder.decode_step(b"\n"),
        (1, Ok(DecodeStatus::Message(max_msg.clone())))
    );

    // Max-length frame coalesced with a subsequent frame.
    let second = Message::new(MessageType::Ok, 9, 1, None).unwrap();
    let second_frame = encode_frame(&second).unwrap();
    let combined = format!("{max_frame}{second_frame}");
    let (consumed1, status1) = decoder.decode_step(combined.as_bytes());
    assert_eq!(consumed1, FRAME_LEN_MAX);
    assert_eq!(status1, Ok(DecodeStatus::Message(max_msg)));

    let (consumed2, status2) = decoder.decode_step(&combined.as_bytes()[consumed1..]);
    assert_eq!(consumed2, second_frame.len());
    assert_eq!(status2, Ok(DecodeStatus::Message(second)));
}

#[test]
fn test_decode_step_frame_too_long() {
    // 513 bytes without delimiter in a single read.
    let mut decoder = StreamDecoder::new();
    let oversized_no_delim = vec![b'a'; FRAME_LEN_MAX];
    assert_eq!(
        decoder.decode_step(&oversized_no_delim),
        (FRAME_LEN_MAX, Err(FrameError::FrameTooLong))
    );

    // 512 bytes without delimiter followed by one extra non-delimiter byte.
    let mut decoder = StreamDecoder::new();
    let max_payload = vec![b'a'; MESSAGE_LEN_MAX];
    assert_eq!(
        decoder.decode_step(&max_payload),
        (MESSAGE_LEN_MAX, Ok(DecodeStatus::Incomplete))
    );
    assert_eq!(
        decoder.decode_step(b"b"),
        (1, Err(FrameError::FrameTooLong))
    );

    // 513-byte payload followed by delimiter (514 bytes total).
    let mut decoder = StreamDecoder::new();
    let mut oversized_with_delim = vec![b'a'; MESSAGE_LEN_MAX + 1];
    oversized_with_delim.push(FRAME_DELIMITER);
    assert_eq!(
        decoder.decode_step(&oversized_with_delim),
        (MESSAGE_LEN_MAX + 2, Err(FrameError::FrameTooLong))
    );
}

#[test]
fn test_decode_step_malformed_frames() {
    let mut decoder = StreamDecoder::new();

    // CRLF without extras.
    let crlf_simple = b"READY@1:001\r\n";
    assert_eq!(
        decoder.decode_step(crlf_simple),
        (crlf_simple.len(), Err(FrameError::Parse(ParseError::InvalidCharacter)))
    );

    // CRLF with extras.
    let crlf_extras = b"JOIN@1:001,version=1\r\n";
    assert_eq!(
        decoder.decode_step(crlf_extras),
        (crlf_extras.len(), Err(FrameError::Parse(ParseError::InvalidCharacter)))
    );

    // CRLF split across two reads.
    let split_part1 = b"JOIN@1:001,version=1\r";
    assert_eq!(
        decoder.decode_step(split_part1),
        (split_part1.len(), Ok(DecodeStatus::Incomplete))
    );
    assert_eq!(
        decoder.decode_step(b"\n"),
        (1, Err(FrameError::Parse(ParseError::InvalidCharacter)))
    );

    // Empty CRLF frame.
    assert_eq!(
        decoder.decode_step(b"\r\n"),
        (2, Err(FrameError::Parse(ParseError::InvalidCharacter)))
    );

    // Bare LF empty frame.
    assert_eq!(
        decoder.decode_step(b"\n"),
        (1, Err(FrameError::Parse(ParseError::TypeNotFound)))
    );

    // Invalid UTF-8 bytes.
    let invalid_utf8 = b"READY@1:001,\xff\n";
    assert_eq!(
        decoder.decode_step(invalid_utf8),
        (invalid_utf8.len(), Err(FrameError::InvalidUtf8))
    );

    // Unknown message type syntax error.
    let unknown_type = b"UNKNOWN@1:001\n";
    assert_eq!(
        decoder.decode_step(unknown_type),
        (unknown_type.len(), Err(FrameError::Parse(ParseError::TypeNotFound)))
    );
}

#[test]
fn test_decode_step_resets_buffer_after_error() {
    let valid_raw = b"READY@1:001\n";
    let valid_msg = Message::new(MessageType::Ready, 1, 1, None).unwrap();

    // Reset after FrameTooLong from a partially buffered frame.
    let mut decoder = StreamDecoder::new();
    let max_payload = vec![b'a'; MESSAGE_LEN_MAX];
    assert_eq!(
        decoder.decode_step(&max_payload),
        (MESSAGE_LEN_MAX, Ok(DecodeStatus::Incomplete))
    );
    assert_eq!(decoder.decode_step(b"z"), (1, Err(FrameError::FrameTooLong)));
    assert_eq!(
        decoder.decode_step(valid_raw),
        (valid_raw.len(), Ok(DecodeStatus::Message(valid_msg.clone())))
    );

    // Reset after InvalidUtf8 from a partially buffered frame.
    let mut decoder = StreamDecoder::new();
    assert_eq!(
        decoder.decode_step(b"READY@1:"),
        (8, Ok(DecodeStatus::Incomplete))
    );
    assert_eq!(
        decoder.decode_step(b"\xff\n"),
        (2, Err(FrameError::InvalidUtf8))
    );
    assert_eq!(
        decoder.decode_step(valid_raw),
        (valid_raw.len(), Ok(DecodeStatus::Message(valid_msg.clone())))
    );

    // Reset after Parse error from a partially buffered frame.
    let mut decoder = StreamDecoder::new();
    assert_eq!(
        decoder.decode_step(b"UNKNOWN@1:001"),
        (13, Ok(DecodeStatus::Incomplete))
    );
    assert_eq!(
        decoder.decode_step(b"\n"),
        (1, Err(FrameError::Parse(ParseError::TypeNotFound)))
    );
    assert_eq!(
        decoder.decode_step(valid_raw),
        (valid_raw.len(), Ok(DecodeStatus::Message(valid_msg)))
    );
}
