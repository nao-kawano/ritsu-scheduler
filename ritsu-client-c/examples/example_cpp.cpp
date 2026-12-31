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

// Define RITSU_CLIENT_IMPLEMENTATION to include the implementation code from ritsu_client.h.
#define RITSU_CLIENT_IMPLEMENTATION
#include "ritsu_client.h"

#include <chrono>
#include <cstdio>
#include <ctime>
#include <iostream>
#include <string>
#include <thread>

#if defined(_WIN32)
#include <timeapi.h>
#if defined(_MSC_VER)
#pragma comment(lib, "winmm.lib")
#endif /* defined(_MSC_VER) */
#endif /* defined(_WIN32) */

// Helper function to output timestamped log messages matching the format used by Python/Rust clients (HH:MM:SS.mmm).
void log_msg(const std::string& message) {
    auto now        = std::chrono::system_clock::now();
    auto time_t_now = std::chrono::system_clock::to_time_t(now);
    auto duration   = now.time_since_epoch();
    auto millis     = std::chrono::duration_cast<std::chrono::milliseconds>(duration).count() % 1000;

    char buf[64];
    std::strftime(buf, sizeof(buf), "%H:%M:%S", std::localtime(&time_t_now));
    std::printf("%s.%03d %s\n", buf, (int)millis, message.c_str());
}

// Prints CLI usage information matching the Python and Rust examples.
void print_usage(const char* prog_name) {
    std::cout
        << "Ritsu C/C++ client example\n\n"
        << "Usage: " << prog_name << " [OPTIONS]\n\n"
        << "Options:\n"
        << "  --transport <udp|tcp|uds>   Transport protocol to use (default: udp)\n"
        << "  --host <HOST>               Server hostname or IP address for udp/tcp (default: 127.0.0.1)\n"
        << "  --port <PORT>               Server port number for udp/tcp (default: 7878)\n"
        << "  --uds-path <PATH>           Unix Domain Socket path for uds (default: /tmp/ritsu.sock)\n"
        << "  --client-id <ID>            Client identifier: 0~999 (default: 1)\n"
        << "  --interval-sec <SEC>        Execution interval in seconds (default: 2.0)\n"
        << "  --startup-wait-sec <SEC>    Timeout for startup phase in seconds (default: 60.0)\n"
        << "  --proc-time-sec <SEC>       Simulated execution time in seconds (default: 0.4)\n"
        << "  --proc-count <COUNT>        Maximum number of executions before exit (default: 5)\n"
        << "  -h, --help                  Print this help message and exit\n";
}

int main(int argc, char* argv[]) {
    // Set default configuration parameters.
    std::string transport   = "udp";
    std::string host        = "127.0.0.1";
    uint16_t port           = 7878;
    std::string uds_path    = "/tmp/ritsu.sock";
    uint16_t client_id      = 1;
    double interval_sec     = 2.0;
    double startup_wait_sec = 60.0;
    double proc_time_sec    = 0.4;
    int proc_count_max      = 5;

    // Simple parser for command line arguments.
    for (int i = 1; i < argc; ++i) {
        // clang-format off
        std::string arg = argv[i];
        if (arg == "-h" || arg == "--help") {
            print_usage(argv[0]);
            return 0;
        }
        else if (arg == "--transport" && i + 1 < argc) transport = argv[++i];
        else if (arg == "--host" && i + 1 < argc) host = argv[++i];
        else if (arg == "--port" && i + 1 < argc) port = static_cast<uint16_t>(std::stoi(argv[++i]));
        else if (arg == "--uds-path" && i + 1 < argc) uds_path = argv[++i];
        else if (arg == "--client-id" && i + 1 < argc) client_id = static_cast<uint16_t>(std::stoi(argv[++i]));
        else if (arg == "--interval-sec" && i + 1 < argc) interval_sec = std::stod(argv[++i]);
        else if (arg == "--startup-wait-sec" && i + 1 < argc) startup_wait_sec = std::stod(argv[++i]);
        else if (arg == "--proc-time-sec" && i + 1 < argc) proc_time_sec = std::stod(argv[++i]);
        else if (arg == "--proc-count" && i + 1 < argc) proc_count_max = std::stoi(argv[++i]);
        // clang-format on
    }

    // Build endpoint from transport option.
    RitsuEndpoint endpoint;
    if (transport == "udp") {
        endpoint = ritsu_endpoint_udp(host.c_str(), port);
    } else if (transport == "tcp") {
        endpoint = ritsu_endpoint_tcp(host.c_str(), port);
    } else if (transport == "uds") {
        endpoint = ritsu_endpoint_uds(uds_path.c_str());
    } else {
        std::cerr << "Unsupported transport: " << transport << " (expected udp, tcp, or uds)" << std::endl;
        return -1;
    }

    RitsuClient client;
    if (!ritsu_client_init(&client, &endpoint, client_id, interval_sec, startup_wait_sec)) {
        std::cerr << "Failed to initialize client" << std::endl;
        return -1;
    }

    if (!ritsu_client_join(&client)) {
        log_msg("failed to join, exit");
        ritsu_client_cleanup(&client);
        return -1;
    }
    log_msg("client joined");

    int proc_count = 0;
    RitsuMessage msg;
    while (true) {
        ritsu_client_wait_next(&client, &msg);
        const char* cycle_str = ritsu_client_get_extra(&msg, "cycle");
        std::string cycle_val = cycle_str ? cycle_str : "N/A";
        log_msg("wait_next done: " + std::string(ritsu_client_get_msg_str(msg.mtype)) + ", cycle=" + cycle_val + ", count=" + std::to_string(proc_count));
        if (msg.mtype == RITSU_MSG_START) {
            char proc_time_buf[32];
            std::snprintf(proc_time_buf, sizeof(proc_time_buf), "%.3f", proc_time_sec);
            log_msg("got START, do some process with " + std::string(proc_time_buf) + " sec ...");

#if defined(_WIN32)
            timeBeginPeriod(1);
#endif /* defined(_WIN32) */
            // Simulate workload execution with sleep.
            std::this_thread::sleep_for(std::chrono::milliseconds((int)(proc_time_sec * 1000)));
#if defined(_WIN32)
            timeEndPeriod(1);
#endif /* defined(_WIN32) */

            // Client must send DONE before sending the next READY (wait_next).
            ritsu_client_notify_done(&client, &msg);
            if (msg.mtype == RITSU_MSG_ERROR) {
                log_msg("failed to notify done or got ERROR, exit");
                break;
            }
        } else if (msg.mtype == RITSU_MSG_SKIP) {
            log_msg("got SKIP, retry");
        } else if (msg.mtype == RITSU_MSG_LATE) {
            log_msg("got LATE, retry");
        } else {
            const char* reason_str = ritsu_client_get_extra(&msg, "reason");
            std::string reason_val = reason_str ? reason_str : "N/A";
            log_msg("got ERROR, going to exit (reason=" + reason_val + ", cid=" + std::to_string(msg.cid) + ")");
            break;
        }

        proc_count++;
        if (proc_count >= proc_count_max) {
            log_msg("completed, going to exit");
            break;
        }
    }

    ritsu_client_exit(&client);
    ritsu_client_cleanup(&client);

    return 0;
}
