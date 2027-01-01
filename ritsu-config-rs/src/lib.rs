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
//! Configuration for scheduler.
//!

mod config;

// export.
pub use config::ClientConfig;
pub use config::ClientConfigBuilder;
pub use config::ClientConfigError;
pub use config::ClientRule;
pub use config::SchedulerConfig;
pub use config::SchedulerConfigError;
pub use config::ServerConfig;
pub use config::ServerConfigError;
pub use config::TransportConfig;
pub use config::UDS_PATH_MAX_LEN;
