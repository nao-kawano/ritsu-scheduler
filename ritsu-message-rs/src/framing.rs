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
//!
//! LF-delimited stream framing for Ritsu messages.
//!

use std::fmt;
use std::str;

use crate::{MESSAGE_LEN_MAX, Message, ParseError};

#[cfg(test)]
#[path = "framing_test.rs"]
mod framing_test;

/* -------------------------------------------------------------------------- */

/// Frame delimiter byte (LF only; CRLF is rejected by message parsing).
pub const FRAME_DELIMITER: u8 = b'\n';
/// Maximum frame length in bytes including the trailing LF delimiter.
pub const FRAME_LEN_MAX: usize = MESSAGE_LEN_MAX + 1;

/* -------------------------------------------------------------------------- */

/// Errors produced while encoding or decoding a stream frame.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum FrameError {
    FrameTooLong,
    InvalidUtf8,
    Parse(ParseError),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::FrameTooLong => write!(f, "frame exceeds maximum length of {FRAME_LEN_MAX} bytes"),
            FrameError::InvalidUtf8 => f.write_str("frame contains invalid UTF-8 bytes"),
            FrameError::Parse(err) => write!(f, "invalid frame message: {err}"),
        }
    }
}

impl std::error::Error for FrameError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FrameError::Parse(err) => Some(err),
            _ => None,
        }
    }
}

impl From<ParseError> for FrameError {
    fn from(err: ParseError) -> Self {
        FrameError::Parse(err)
    }
}

/// Outcome of a single incremental decode step.
#[derive(Debug, PartialEq, Eq)]
pub enum DecodeStatus {
    Incomplete,
    Message(Message),
}

/* -------------------------------------------------------------------------- */

/// Encodes a message as a single LF-terminated stream frame.
pub fn encode_frame(msg: &Message) -> Result<String, FrameError> {
    let mut frame = msg.to_str()?;
    frame.push(FRAME_DELIMITER as char);
    Ok(frame)
}

/* -------------------------------------------------------------------------- */

/// Fixed-capacity sans-I/O decoder for LF-delimited Ritsu message frames.
#[derive(Debug)]
pub struct StreamDecoder {
    buf: [u8; MESSAGE_LEN_MAX],
    len: usize,
}

impl Default for StreamDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamDecoder {
    /// Creates a new empty stream decoder.
    pub fn new() -> Self {
        Self {
            buf: [0u8; MESSAGE_LEN_MAX],
            len: 0,
        }
    }

    /// Decodes at most one frame from the beginning of `input`.
    ///
    /// Returns the number of bytes consumed from `input` together with the decode status
    /// or frame error. Internal buffered state is reset whenever a frame finishes or errors.
    pub fn decode_step(&mut self, input: &[u8]) -> (usize, Result<DecodeStatus, FrameError>) {
        if input.is_empty() {
            return (0, Ok(DecodeStatus::Incomplete));
        }

        match input.iter().position(|&b| b == FRAME_DELIMITER) {
            Some(delim_pos) => {
                let consumed = delim_pos + 1;
                let payload_chunk = &input[..delim_pos];
                let total_len = self.len + payload_chunk.len();

                // Reject frames whose payload exceeds MESSAGE_LEN_MAX before parsing.
                if total_len > MESSAGE_LEN_MAX {
                    self.len = 0;
                    return (consumed, Err(FrameError::FrameTooLong));
                }

                // Fast path: parse directly without copying when no partial frame is buffered.
                if self.len == 0 {
                    return (consumed, parse_payload(payload_chunk));
                }

                self.buf[self.len..total_len].copy_from_slice(payload_chunk);
                let result = parse_payload(&self.buf[..total_len]);
                self.len = 0;
                (consumed, result)
            }
            None => {
                let consumed = input.len();
                let total_len = self.len + consumed;

                // Reject frames that exceed MESSAGE_LEN_MAX even before a delimiter arrives.
                if total_len > MESSAGE_LEN_MAX {
                    self.len = 0;
                    return (consumed, Err(FrameError::FrameTooLong));
                }

                self.buf[self.len..total_len].copy_from_slice(input);
                self.len = total_len;
                (consumed, Ok(DecodeStatus::Incomplete))
            }
        }
    }
}

/* -------------------------------------------------------------------------- */

/// Validates UTF-8 and parses a single delimiter-free frame payload.
fn parse_payload(payload: &[u8]) -> Result<DecodeStatus, FrameError> {
    let text = str::from_utf8(payload).map_err(|_| FrameError::InvalidUtf8)?;
    let msg = Message::from_str(text)?;
    Ok(DecodeStatus::Message(msg))
}
