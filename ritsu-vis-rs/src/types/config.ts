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
/**
 * Ritsu Configuration Types
 * Based on ritsu-config-rs structure.
 */

/**
 * Permitted server transport types.
 */
export const TRANSPORT_TYPES = ['udp', 'tcp', 'uds'] as const;
export type TransportType = (typeof TRANSPORT_TYPES)[number];

/**
 * Transport endpoint configuration for the server.
 * Mirrors ritsu_config::TransportConfig tagged enum structure.
 */
export type TransportConfig =
  | {
    type: 'udp';
    addr: string;
    port: number;
  }
  | {
    type: 'tcp';
    addr: string;
    port: number;
  }
  | {
    type: 'uds';
    path: string;
  };

/**
 * Cross-platform safe maximum length (in UTF-8 bytes) for a UDS socket path
 * (based on macOS `sun_path` 104 bytes minus 1 NUL terminator).
 * NOTE: Mirrors `UDS_PATH_MAX_LEN` in `ritsu-config-rs/src/config.rs`.
 */
export const UDS_PATH_MAX_LEN = 103;

/**
 * Default endpoint values shared between baseline config and editor drafts.
 */
export const DEFAULT_TRANSPORT_ADDR = '127.0.0.1';
export const DEFAULT_TRANSPORT_PORT = 7878;
export const DEFAULT_TRANSPORT_UDS_PATH = '/tmp/ritsu.sock';

/**
 * Default baseline configuration for server transport settings.
 */
export const DEFAULT_TRANSPORT_CONFIG: Readonly<TransportConfig> = Object.freeze({
  type: 'udp',
  addr: DEFAULT_TRANSPORT_ADDR,
  port: DEFAULT_TRANSPORT_PORT,
});

/**
 * Permitted log levels in ascending order of verbosity.
 */
export const LOG_LEVELS = ['off', 'error', 'warn', 'info', 'debug', 'trace'] as const;
export type LogLevel = (typeof LOG_LEVELS)[number];

/**
 * Default log level for console output.
 */
export const DEFAULT_LOG_LEVEL: LogLevel = 'info';

/**
 * Default log level for file output.
 */
export const DEFAULT_LOG_FILE_LEVEL: LogLevel = 'debug';

/**
 * Returns the numeric verbosity priority for a log level (higher number = more verbose).
 * Returns -1 if the level is unknown.
 */
export const getLogLevelPriority = (level: string): number => {
  return LOG_LEVELS.indexOf(level.toLowerCase() as LogLevel);
};

export interface ServerConfig {
  cycle_time_ms: number;
  startup_timeout_ms: number;
  shutdown_timeout_ms: number;
  stats_interval_cycle: number;
  log_level: LogLevel;
  log_file_dir: string;
  log_file_level: LogLevel;
  transport: TransportConfig;
}

export interface ClientConfig {
  client_id: number;
  start_cycle: number;
  interval: number;
  offset: number;
  depends: number[];
  max_consecutive_faults: number;
  display_name: string;
  expected_duration_ms: number;
}

/**
 * Default baseline configuration for server settings.
 */
export const DEFAULT_SERVER_CONFIG: Readonly<ServerConfig> = Object.freeze({
  cycle_time_ms: 50,
  startup_timeout_ms: 0,
  shutdown_timeout_ms: 0,
  stats_interval_cycle: 0,
  log_level: DEFAULT_LOG_LEVEL,
  log_file_dir: '',
  log_file_level: DEFAULT_LOG_FILE_LEVEL,
  transport: DEFAULT_TRANSPORT_CONFIG,
});

/**
 * Default baseline template for client configuration.
 */
export const DEFAULT_CLIENT_CONFIG: Readonly<ClientConfig> = Object.freeze({
  client_id: 0,
  start_cycle: 0,
  interval: 1,
  offset: 0,
  depends: [],
  max_consecutive_faults: 0,
  display_name: '',
  expected_duration_ms: 10,
});

export interface SchedulerConfig {
  server_config: ServerConfig;
  client_configs: ClientConfig[];
}

// -- Wrapped configuration for Vue instance management.

export interface ClientConfigUI {
  configId: number;
  data: ClientConfig;
}

export interface SchedulerConfigUI {
  sessionId: number;
  server_config: ServerConfig;
  client_configs: ClientConfigUI[];
}
