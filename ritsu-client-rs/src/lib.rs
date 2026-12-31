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
//! Client for Ritsu.
//!

mod ritsu_client;
mod ritsu_client_config;
mod transport;

// export.
pub use ritsu_client::RitsuClient;
pub use ritsu_client_config::{RitsuClientConfig, RitsuEndpoint};

// Re-export external types used in public API.
pub use ritsu_message::Message;
pub use ritsu_message::MessageType;
