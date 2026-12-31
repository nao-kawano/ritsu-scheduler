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

#define RITSU_CLIENT_IMPLEMENTATION
#include "ritsu_client.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#if defined(_WIN32)
#include <timeapi.h>
#include <windows.h>
#if defined(_MSC_VER)
#pragma comment(lib, "winmm.lib")
#endif /* defined(_MSC_VER) */
#else  /* defined(_WIN32) */
#include <unistd.h>
#endif /* defined(_WIN32) */

// -----------------------------------------------------------------------------
// Node Identity & Scheduler Constants
// -----------------------------------------------------------------------------
#define NODE_NAME        "motor_node"
#define HOST             "127.0.0.1"
#define PORT             7878
#define CLIENT_ID        50
#define INTERVAL_SEC     0.2
#define STARTUP_WAIT_SEC 60.0

// Zero-indexed running cycle after which the tail node initiates shutdown.
#define FINAL_RUNNING_CYCLE 24

// Simulated motor actuation duration range in milliseconds.
#define MIN_DURATION_MS 18.0
#define MAX_DURATION_MS 22.0

// -----------------------------------------------------------------------------
// Timing, Scenario & Terminal Helpers
// -----------------------------------------------------------------------------

// Sleep for the specified duration in milliseconds.
static void sleep_ms(double ms) {
#if defined(_WIN32)
    timeBeginPeriod(1);
    Sleep((DWORD)(ms + 0.5));
    timeEndPeriod(1);
#else
    struct timespec ts;
    ts.tv_sec  = (time_t)(ms / 1000.0);
    ts.tv_nsec = (long)((ms - (double)(ts.tv_sec * 1000)) * 1000000.0);
    nanosleep(&ts, NULL);
#endif
}

// Return a high-resolution monotonic timestamp in milliseconds.
static double get_time_ms(void) {
#if defined(_WIN32)
    static LARGE_INTEGER freq;
    static int initialized = 0;
    if (!initialized) {
        QueryPerformanceFrequency(&freq);
        initialized = 1;
    }
    LARGE_INTEGER now;
    QueryPerformanceCounter(&now);
    return (double)now.QuadPart * 1000.0 / (double)freq.QuadPart;
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1000000.0;
#endif
}

// Return a pseudo-random value within [min_val, max_val].
static double random_range(double min_val, double max_val) {
    double r = (double)rand() / (double)RAND_MAX;
    return min_val + r * (max_val - min_val);
}

// Return the wheel servo status message for the given 0-indexed cycle.
static const char* get_scenario_message(int running_cycle) {
    if (running_cycle <= 6) {
        return "Wheel servos: FL:300rpm, FR:300rpm, RL:300rpm, RR:300rpm";
    } else if (running_cycle <= 13) {
        return "Wheel servos: FL:240rpm, FR:340rpm, RL:240rpm, RR:340rpm";
    } else if (running_cycle <= 19) {
        return "Wheel servos: FL:330rpm, FR:270rpm, RL:330rpm, RR:270rpm";
    } else {
        return "Wheel servos: FL:300rpm, FR:300rpm, RL:300rpm, RR:300rpm";
    }
}

// Block until the user presses Enter so terminal logs remain visible.
static void wait_for_enter(void) {
    printf("\n[Process completed] Press Enter key to close...\n");
    fflush(stdout);
    (void)getchar();
}

// -----------------------------------------------------------------------------
// Main Control Loop
// -----------------------------------------------------------------------------
int main(void) {
    srand((unsigned int)time(NULL) ^ (unsigned int)CLIENT_ID);

    // Initialize and join Ritsu scheduler as client 50 (tail node after planner_node).
    RitsuEndpoint endpoint = ritsu_endpoint_udp(HOST, PORT);
    RitsuClient client;
    if (!ritsu_client_init(&client, &endpoint, CLIENT_ID, INTERVAL_SEC, STARTUP_WAIT_SEC)) {
        printf("[%s] Failed to initialize client\n", NODE_NAME);
        wait_for_enter();
        return 1;
    }

    if (!ritsu_client_join(&client)) {
        printf("[%s] Failed to join server at %s:%u\n", NODE_NAME, HOST, PORT);
        ritsu_client_cleanup(&client);
        wait_for_enter();
        return 1;
    }
    printf("[%s] Joined server at %s:%u (CID: %u, interval: %.3fs)\n",
           NODE_NAME, HOST, PORT, CLIENT_ID, INTERVAL_SEC);

    int proc_count = 0;
    RitsuMessage msg;
    while (true) {
        fflush(stdout);
        ritsu_client_wait_next(&client, &msg);

        if (msg.mtype == RITSU_MSG_START) {
            const char* cycle_str = ritsu_client_get_extra(&msg, "cycle");
            int running_cycle     = cycle_str ? atoi(cycle_str) : proc_count;
            proc_count++;

            double target_duration = random_range(MIN_DURATION_MS, MAX_DURATION_MS);
            double start_time      = get_time_ms();
            sleep_ms(target_duration);
            double proc_ms = get_time_ms() - start_time;

            const char* scenario_msg = get_scenario_message(running_cycle);
            printf("[Cyc %02d] [%s] %s proc_ms=%.2f\n",
                   running_cycle, NODE_NAME, scenario_msg, proc_ms);

            ritsu_client_notify_done(&client, &msg);
            if (msg.mtype == RITSU_MSG_ERROR) {
                printf("[%s] Received ERROR on notify_done, exiting\n", NODE_NAME);
                break;
            }

            if (running_cycle >= FINAL_RUNNING_CYCLE) {
                break;
            }

        } else if (msg.mtype == RITSU_MSG_SKIP || msg.mtype == RITSU_MSG_LATE) {
            proc_count++;
            const char* msg_label = (msg.mtype == RITSU_MSG_SKIP) ? "SKIP" : "LATE";
            printf("[%s] Received %s, skipping execution for this cycle\n", NODE_NAME, msg_label);
            continue;

        } else if (msg.mtype == RITSU_MSG_ERROR) {
            const char* reason = ritsu_client_get_extra(&msg, "reason");
            const char* cid    = ritsu_client_get_extra(&msg, "cid");
            printf("[%s] Exiting on ERROR (reason=%s, cid=%s)\n",
                   NODE_NAME,
                   reason ? reason : "N/A",
                   cid ? cid : "N/A");
            break;

        } else {
            printf("[%s] Exiting due to unexpected message type: %d\n", NODE_NAME, (int)msg.mtype);
            break;
        }
    }
    fflush(stdout);

    ritsu_client_exit(&client);
    ritsu_client_cleanup(&client);

    wait_for_enter();
    return 0;
}
