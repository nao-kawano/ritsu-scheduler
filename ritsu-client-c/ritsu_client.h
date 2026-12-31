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
#ifndef RITSU_CLIENT_H
#define RITSU_CLIENT_H

#define RITSU_CLIENT_VERSION_MAJOR 0
#define RITSU_CLIENT_VERSION_MINOR 5
#define RITSU_CLIENT_VERSION_PATCH 0
#define RITSU_CLIENT_VERSION       "0.5.0"

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif /* WIN32_LEAN_AND_MEAN */
#include <winsock2.h>
#include <ws2tcpip.h>
typedef SOCKET RITSU_SOCKET;
#else /* defined(_WIN32) */
#include <netinet/in.h>
#include <sys/socket.h>
typedef int RITSU_SOCKET;
#endif /* defined(_WIN32) */

/* -------------------------------------------------------------------------- */
/* Internal Logging Configuration */

/*
 * Log level configuration for internal library logging (outputs to stderr).
 * Available levels:
 *   RITSU_CLIENT_LOG_LEVEL_OFF   0: Completely silent.
 *   RITSU_CLIENT_LOG_LEVEL_ERROR 1: Critical errors only.
 *   RITSU_CLIENT_LOG_LEVEL_WARN  2: Warnings, retries, and mismatches (DEFAULT).
 *   RITSU_CLIENT_LOG_LEVEL_DEBUG 3: Full packet trace (>> send, << recv) and details.
 */
#define RITSU_CLIENT_LOG_LEVEL_OFF   0
#define RITSU_CLIENT_LOG_LEVEL_ERROR 1
#define RITSU_CLIENT_LOG_LEVEL_WARN  2
#define RITSU_CLIENT_LOG_LEVEL_DEBUG 3

#ifndef RITSU_CLIENT_LOG_LEVEL
#define RITSU_CLIENT_LOG_LEVEL RITSU_CLIENT_LOG_LEVEL_WARN
#endif

/* -------------------------------------------------------------------------- */
/* Protocol & Framing Constants */
/*
 * NOTE: See also ritsu-message-rs/src/message.rs and ritsu-message-rs/src/framing.rs.
 */

#define RITSU_PROTOCOL_VERSION "1"
#define RITSU_MSG_ID_LEN       1
#define RITSU_MSG_ID_MAX       9
#define RITSU_CLIENT_ID_LEN    3
#define RITSU_CLIENT_ID_MAX    999
#define RITSU_MESSAGE_LEN_MAX  512

#define RITSU_FRAME_DELIMITER '\n'
#define RITSU_FRAME_LEN_MAX   (RITSU_MESSAGE_LEN_MAX + 1)

// Internal buffer capacity limits for the C client.
#define RITSU_HOST_LEN_MAX       128
#define RITSU_PATH_LEN_MAX       128
#define RITSU_MESSAGE_EXTRAS_MAX 8
#define RITSU_KEY_LEN_MAX        32
#define RITSU_VAL_LEN_MAX        64

// Default timeout constants in seconds.
#define RITSU_TIMEOUT_SEC_UDP_DEFAULT           0.003
#define RITSU_TIMEOUT_SEC_STREAM_DEFAULT        1.0
#define RITSU_TIMEOUT_SEC_READY_STARTUP_DEFAULT 5.0

// Protocol message type string representations.
#define RITSU_STR_JOIN   "JOIN"
#define RITSU_STR_READY  "READY"
#define RITSU_STR_DONE   "DONE"
#define RITSU_STR_EXIT   "EXIT"
#define RITSU_STR_JOINED "JOINED"
#define RITSU_STR_START  "START"
#define RITSU_STR_OK     "OK"
#define RITSU_STR_SKIP   "SKIP"
#define RITSU_STR_LATE   "LATE"
#define RITSU_STR_ERROR  "ERROR"

/* -------------------------------------------------------------------------- */
/* Public Types */

// Message types compatible with Rust and Python clients.
typedef enum {
    RITSU_MSG_JOIN,
    RITSU_MSG_READY,
    RITSU_MSG_DONE,
    RITSU_MSG_EXIT,
    RITSU_MSG_JOINED,
    RITSU_MSG_START,
    RITSU_MSG_OK,
    RITSU_MSG_SKIP,
    RITSU_MSG_LATE,
    RITSU_MSG_ERROR
} RitsuMessageType;

// Key-Value pair for extra parameters.
typedef struct {
    char key[RITSU_KEY_LEN_MAX];
    char value[RITSU_VAL_LEN_MAX];
} RitsuExtraParam;

// Structure representing a message.
typedef struct {
    RitsuMessageType mtype;
    uint8_t mid;   // Message ID (0 ~ 9)
    uint16_t cid;  // Client ID (0 ~ 999)
    RitsuExtraParam extras[RITSU_MESSAGE_EXTRAS_MAX];
    uint32_t extras_count;
} RitsuMessage;

// Supported transport protocol types.
typedef enum {
    RITSU_TRANSPORT_UDP,
    RITSU_TRANSPORT_TCP,
    RITSU_TRANSPORT_UDS
} RitsuTransportType;

// Server endpoint specifying the transport protocol and destination address.
// Host and path strings are copied into internal fixed-size buffers on creation.
typedef struct {
    RitsuTransportType type;
    union {
        struct {
            char host[RITSU_HOST_LEN_MAX];
            uint16_t port;
        } udp;
        struct {
            char host[RITSU_HOST_LEN_MAX];
            uint16_t port;
        } tcp;
        struct {
            char path[RITSU_PATH_LEN_MAX];
        } uds;
    } params;
} RitsuEndpoint;

// Configuration options for client timeouts and retry counts.
// Stream transports (TCP / UDS) ignore all retry_count_* fields.
typedef struct {
    double timeout_sec_join;
    uint32_t retry_count_join;
    double timeout_sec_ready_startup;
    uint32_t retry_count_ready_startup;
    double timeout_sec_ready;
    uint32_t retry_count_ready;
    double timeout_sec_done;
    uint32_t retry_count_done;
    double timeout_sec_exit;
    uint32_t retry_count_exit;
} RitsuClientConfig;

// Structure representing the client instance state and settings.
typedef struct {
    // Endpoint destination, client identity, and configuration parameters.
    RitsuEndpoint endpoint;
    uint16_t client_id;
    RitsuClientConfig config;

    // Low-level socket handle and transport-specific runtime state.
    RITSU_SOCKET sock;
    union {
        // UDP-specific runtime state.
        struct {
            struct sockaddr_in server_addr;
        } udp;
        // Stream-specific runtime state (TCP / UDS).
        struct {
            char rx_buf[RITSU_FRAME_LEN_MAX + 1];
            size_t rx_len;
        } stream;
    } transport;

    // Protocol session and sequence control states.
    bool connected;
    bool startup;
    uint8_t message_id;
#if defined(_WIN32)
    bool wsa_initialized;
#endif /* defined(_WIN32) */
} RitsuClient;

/* -------------------------------------------------------------------------- */
/* Public API */

#ifdef __cplusplus
extern "C" {
#endif /* __cplusplus */

// Creates a UDP endpoint specification.
// Invalid inputs (NULL, empty, or >= RITSU_HOST_LEN_MAX) leave host empty without
// silent truncation so ritsu_client_init* safely rejects the endpoint.
RitsuEndpoint ritsu_endpoint_udp(const char* host, uint16_t port);

// Creates a TCP endpoint specification.
// Invalid inputs (NULL, empty, or >= RITSU_HOST_LEN_MAX) leave host empty without
// silent truncation so ritsu_client_init* safely rejects the endpoint.
RitsuEndpoint ritsu_endpoint_tcp(const char* host, uint16_t port);

// Creates a Unix Domain Socket (SOCK_STREAM, Unix only) endpoint specification.
// Invalid inputs (NULL, empty, or >= RITSU_PATH_LEN_MAX) leave path empty without
// silent truncation so ritsu_client_init* safely rejects the endpoint.
RitsuEndpoint ritsu_endpoint_uds(const char* path);

// Initializes a RitsuClientConfig with defaults tailored to the given endpoint transport.
bool ritsu_client_config_init(RitsuClientConfig* config, const RitsuEndpoint* endpoint, double interval_sec, double startup_wait_sec);

// Initializes the client instance with default configurations for the given endpoint.
bool ritsu_client_init(RitsuClient* client, const RitsuEndpoint* endpoint, uint16_t client_id, double interval_sec, double startup_wait_sec);

// Initializes the client instance with custom configurations for the given endpoint.
bool ritsu_client_init_with_config(RitsuClient* client, const RitsuEndpoint* endpoint, uint16_t client_id, const RitsuClientConfig* config);

// Cleans up resources allocated for the client instance.
void ritsu_client_cleanup(RitsuClient* client);

// Returns whether the client currently holds an active connection to the server.
// After receiving RITSU_MSG_ERROR from wait_next or notify_done, this distinguishes
// a server-sent ERROR (true) from a closed transport failure (false).
bool ritsu_client_is_connected(const RitsuClient* client);

// Opens the transport connection and sends a JOIN message to the server.
bool ritsu_client_join(RitsuClient* client);

// Sends an EXIT message to the server and closes the transport connection.
void ritsu_client_exit(RitsuClient* client);

// Sends a READY message and waits for the next execution command.
// Returns true if a matching response was received; false on error or timeout.
bool ritsu_client_wait_next(RitsuClient* client, RitsuMessage* out_msg);

// Sends a DONE message to the server to notify execution completion.
// Returns true if a matching response was received; false on error or timeout.
bool ritsu_client_notify_done(RitsuClient* client, RitsuMessage* out_msg);

// Retrieves the value of a specific extra parameter key from the message.
// Returns NULL if the specified key is not found.
const char* ritsu_client_get_extra(const RitsuMessage* msg, const char* key);

// Maps RitsuMessageType values to their string representations.
const char* ritsu_client_get_msg_str(RitsuMessageType mtype);

// Maps string representations to their corresponding RitsuMessageType values.
// Returns true on success, or false if the string is invalid.
bool ritsu_client_get_msg_type(const char* type_str, RitsuMessageType* out_mtype);

#ifdef __cplusplus
}
#endif /* __cplusplus */

#endif /* RITSU_CLIENT_H */

/* ==========================================================================
   IMPLEMENTATION SECTION
   ========================================================================== */
#ifdef RITSU_CLIENT_IMPLEMENTATION

#include <stdarg.h>
#include <stdio.h>
#include <string.h>

#if defined(_WIN32)
#include <timeapi.h>
#include <windows.h>
#if defined(_MSC_VER)
#pragma comment(lib, "ws2_32.lib")
#pragma comment(lib, "winmm.lib")
#endif /* defined(_MSC_VER) */
typedef int socklen_t;
typedef int ritsu_sock_io_t;
typedef int ritsu_sock_len_t;
#define RITSU_SOCK_IS_INVALID(s) ((s) == INVALID_SOCKET)
#define RITSU_SOCKET_ERROR       SOCKET_ERROR
#define RITSU_INVALID_SOCKET     INVALID_SOCKET
#define ritsu_closesocket        closesocket

#else /* defined(_WIN32) */
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <sys/time.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>
typedef ssize_t ritsu_sock_io_t;
typedef size_t ritsu_sock_len_t;
#define RITSU_SOCK_IS_INVALID(s) ((s) < 0)
#define RITSU_SOCKET_ERROR       (-1)
#define RITSU_INVALID_SOCKET     (-1)
#define ritsu_closesocket        close
#endif /* defined(_WIN32) */

#if defined(MSG_NOSIGNAL)
#define RITSU_SEND_FLAGS MSG_NOSIGNAL
#else /* defined(MSG_NOSIGNAL) */
#define RITSU_SEND_FLAGS 0
#endif /* defined(MSG_NOSIGNAL) */

/* -------------------------------------------------------------------------- */
/* Internal Logging */

#if RITSU_CLIENT_LOG_LEVEL > RITSU_CLIENT_LOG_LEVEL_OFF
// Thread-safe core logger with millisecond precision timestamp and level prefix.
static inline void ritsu_log_print(const char* level_str, const char* fmt, ...) {
    int hours = 0, minutes = 0, seconds = 0, millis = 0;

    // Get current local time with millisecond precision.
#if defined(_WIN32)
    SYSTEMTIME st;
    GetLocalTime(&st);
    hours   = st.wHour;
    minutes = st.wMinute;
    seconds = st.wSecond;
    millis  = st.wMilliseconds;
#else  /* defined(_WIN32) */
    struct timeval tv;
    gettimeofday(&tv, NULL);
    struct tm* tm_info = localtime(&tv.tv_sec);
    if (tm_info) {
        hours   = tm_info->tm_hour;
        minutes = tm_info->tm_min;
        seconds = tm_info->tm_sec;
    }
    millis = (int)(tv.tv_usec / 1000);
#endif /* defined(_WIN32) */

    // Format timestamp and level prefix (HH:MM:SS.mmm [LEVEL] ).
    char line_buf[RITSU_MESSAGE_LEN_MAX + 128];
    int len = snprintf(line_buf, sizeof(line_buf), "%02d:%02d:%02d.%03d [%s] ", hours, minutes, seconds, millis, level_str ? level_str : "LOG");
    if (len < 0 || (size_t)len >= sizeof(line_buf)) {
        return;
    }

    // Append formatted message body.
    va_list args;
    va_start(args, fmt);
    int body_len = vsnprintf(line_buf + len, sizeof(line_buf) - (size_t)len, fmt, args);
    va_end(args);
    if (body_len < 0) {
        return;
    }

    // Ensure trailing newline (truncate if necessary).
    size_t total_len = strlen(line_buf);
    if (total_len >= sizeof(line_buf) - 1) {
        total_len = sizeof(line_buf) - 2;
    }
    line_buf[total_len]     = '\n';
    line_buf[total_len + 1] = '\0';

    // Write to stderr atomically (thread-safe).
#if defined(_WIN32)
    _lock_file(stderr);
    fputs(line_buf, stderr);
    fflush(stderr);
    _unlock_file(stderr);
#else  /* defined(_WIN32) */
    flockfile(stderr);
    fputs(line_buf, stderr);
    fflush(stderr);
    funlockfile(stderr);
#endif /* defined(_WIN32) */
}
#endif /* RITSU_CLIENT_LOG_LEVEL > RITSU_CLIENT_LOG_LEVEL_OFF */

#if RITSU_CLIENT_LOG_LEVEL >= RITSU_CLIENT_LOG_LEVEL_ERROR
// Formats the client endpoint using the shared display convention.
static inline void ritsu_format_endpoint(const RitsuClient* client, char* buf, size_t buf_size) {
    if (!buf || buf_size == 0) {
        return;
    }
    if (!client) {
        buf[0] = '\0';
        return;
    }
    switch (client->endpoint.type) {
        case RITSU_TRANSPORT_UDP:
            snprintf(buf, buf_size, "udp (%s:%u)", client->endpoint.params.udp.host, (unsigned int)client->endpoint.params.udp.port);
            break;
        case RITSU_TRANSPORT_TCP:
            snprintf(buf, buf_size, "tcp (%s:%u)", client->endpoint.params.tcp.host, (unsigned int)client->endpoint.params.tcp.port);
            break;
        case RITSU_TRANSPORT_UDS:
            snprintf(buf, buf_size, "uds (%s)", client->endpoint.params.uds.path);
            break;
        default:
            snprintf(buf, buf_size, "unknown");
            break;
    }
}
#endif /* RITSU_CLIENT_LOG_LEVEL >= RITSU_CLIENT_LOG_LEVEL_ERROR */

#if RITSU_CLIENT_LOG_LEVEL >= RITSU_CLIENT_LOG_LEVEL_DEBUG
// Formats and logs outgoing UDP communication messages with retry attempt metadata.
static inline void ritsu_log_comm_send_udp(const RitsuClient* client, RitsuMessageType mtype, uint32_t count, uint32_t retry_count, double timeout_sec) {
    if (!client) {
        return;
    }
    ritsu_log_print("DEBUG", ">> send %s CID:%03u MID:%u (%u/%u) t/o=%.3fs",
                    ritsu_client_get_msg_str(mtype),
                    (unsigned int)client->client_id,
                    (unsigned int)client->message_id,
                    count + 1,
                    1 + retry_count,
                    timeout_sec);
}

// Formats and logs outgoing stream communication messages.
static inline void ritsu_log_comm_send_stream(const RitsuClient* client, RitsuMessageType mtype, double timeout_sec) {
    if (!client) {
        return;
    }
    ritsu_log_print("DEBUG", ">> send %s CID:%03u MID:%u t/o=%.3fs",
                    ritsu_client_get_msg_str(mtype),
                    (unsigned int)client->client_id,
                    (unsigned int)client->message_id,
                    timeout_sec);
}

// Formats and logs incoming communication messages.
static inline void ritsu_log_comm_recv(const RitsuClient* client, RitsuMessageType mtype, uint8_t mid, const char* req_name) {
    if (!client) {
        return;
    }
    const char* type_name = ritsu_client_get_msg_str(mtype);
    if (req_name && req_name[0] != '\0') {
        ritsu_log_print("DEBUG", "<< recv %s for %s CID:%03u MID:%u", type_name, req_name, (unsigned int)client->client_id, (unsigned int)mid);
    } else {
        ritsu_log_print("DEBUG", "<< recv %s CID:%03u MID:%u", type_name, (unsigned int)client->client_id, (unsigned int)mid);
    }
}
#endif /* RITSU_CLIENT_LOG_LEVEL >= RITSU_CLIENT_LOG_LEVEL_DEBUG */

/* Logging macros for compile-time elimination based on RITSU_CLIENT_LOG_LEVEL. */
#if RITSU_CLIENT_LOG_LEVEL >= RITSU_CLIENT_LOG_LEVEL_ERROR
#define RITSU_LOG_ERROR(...) ritsu_log_print("ERROR", __VA_ARGS__)
#else
#define RITSU_LOG_ERROR(...) ((void)0)
#endif

#if RITSU_CLIENT_LOG_LEVEL >= RITSU_CLIENT_LOG_LEVEL_WARN
#define RITSU_LOG_WARN(...) ritsu_log_print("WARN", __VA_ARGS__)
#else
#define RITSU_LOG_WARN(...) ((void)0)
#endif

#if RITSU_CLIENT_LOG_LEVEL >= RITSU_CLIENT_LOG_LEVEL_DEBUG
#define RITSU_LOG_DEBUG(...)                                                    ritsu_log_print("DEBUG", __VA_ARGS__)
#define RITSU_LOG_COMM_SEND_UDP(client, mtype, count, retry_count, timeout_sec) ritsu_log_comm_send_udp(client, mtype, count, retry_count, timeout_sec)
#define RITSU_LOG_COMM_SEND_STREAM(client, mtype, timeout_sec)                  ritsu_log_comm_send_stream(client, mtype, timeout_sec)
#define RITSU_LOG_COMM_RECV(client, mtype, mid, req_name)                       ritsu_log_comm_recv(client, mtype, mid, req_name)
#else
#define RITSU_LOG_DEBUG(...)                                                    ((void)0)
#define RITSU_LOG_COMM_SEND_UDP(client, mtype, count, retry_count, timeout_sec) ((void)0)
#define RITSU_LOG_COMM_SEND_STREAM(client, mtype, timeout_sec)                  ((void)0)
#define RITSU_LOG_COMM_RECV(client, mtype, mid, req_name)                       ((void)0)
#endif

/* -------------------------------------------------------------------------- */
/* Utility & Timer Helpers */

// Returns the current monotonic time in seconds.
static double ritsu_get_time_sec(void) {
#if defined(_WIN32)
    LARGE_INTEGER freq, count;
    QueryPerformanceFrequency(&freq);
    QueryPerformanceCounter(&count);
    return (double)count.QuadPart / (double)freq.QuadPart;
#else  /* defined(_WIN32) */
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec * 1e-9;
#endif /* defined(_WIN32) */
}

// Returns true when timeout_sec is finite and strictly positive (no libm dependency).
static bool ritsu_validate_timeout(double timeout_sec) {
    return (timeout_sec > 0.0) && ((timeout_sec - timeout_sec) == 0.0);
}

// Requests 1ms multimedia timer resolution on Windows; no-op on other platforms.
static inline bool ritsu_timer_begin(void) {
#if defined(_WIN32)
    return timeBeginPeriod(1) == TIMERR_NOERROR;
#else  /* defined(_WIN32) */
    return false;
#endif /* defined(_WIN32) */
}

// Restores the default Windows timer resolution if previously enabled.
static inline void ritsu_timer_end(bool active) {
#if defined(_WIN32)
    if (active) {
        timeEndPeriod(1);
    }
#else  /* defined(_WIN32) */
    (void)active;
#endif /* defined(_WIN32) */
}

// Initializes out_msg to a clean RITSU_MSG_ERROR value.
static void ritsu_message_init_error(RitsuMessage* out_msg, uint16_t cid, uint8_t mid) {
    if (!out_msg) {
        return;
    }
    memset(out_msg, 0, sizeof(RitsuMessage));
    out_msg->mtype        = RITSU_MSG_ERROR;
    out_msg->cid          = cid;
    out_msg->mid          = mid;
    out_msg->extras_count = 0;
}

/* -------------------------------------------------------------------------- */
/* Message Framing */

// Returns true if the byte slice contains CR or LF characters.
static bool ritsu_contains_line_break(const char* data, size_t len) {
    for (size_t i = 0; i < len; i++) {
        if (data[i] == '\r' || data[i] == '\n') {
            return true;
        }
    }
    return false;
}

// Validates that the given byte slice is well-formed RFC 3629 UTF-8.
static bool ritsu_is_valid_utf8(const unsigned char* data, size_t len) {
    size_t i = 0;
    while (i < len) {
        unsigned char b0 = data[i];
        if (b0 <= 0x7F) {
            i += 1;
        } else if (b0 >= 0xC2 && b0 <= 0xDF) {
            if (i + 1 >= len) {
                return false;
            }
            unsigned char b1 = data[i + 1];
            if (b1 < 0x80 || b1 > 0xBF) {
                return false;
            }
            i += 2;
        } else if (b0 == 0xE0) {
            if (i + 2 >= len) {
                return false;
            }
            unsigned char b1 = data[i + 1];
            unsigned char b2 = data[i + 2];
            if (b1 < 0xA0 || b1 > 0xBF || b2 < 0x80 || b2 > 0xBF) {
                return false;
            }
            i += 3;
        } else if ((b0 >= 0xE1 && b0 <= 0xEC) || (b0 >= 0xEE && b0 <= 0xEF)) {
            if (i + 2 >= len) {
                return false;
            }
            unsigned char b1 = data[i + 1];
            unsigned char b2 = data[i + 2];
            if (b1 < 0x80 || b1 > 0xBF || b2 < 0x80 || b2 > 0xBF) {
                return false;
            }
            i += 3;
        } else if (b0 == 0xED) {
            // Reject UTF-16 surrogate code points (U+D800..U+DFFF).
            if (i + 2 >= len) {
                return false;
            }
            unsigned char b1 = data[i + 1];
            unsigned char b2 = data[i + 2];
            if (b1 < 0x80 || b1 > 0x9F || b2 < 0x80 || b2 > 0xBF) {
                return false;
            }
            i += 3;
        } else if (b0 == 0xF0) {
            if (i + 3 >= len) {
                return false;
            }
            unsigned char b1 = data[i + 1];
            unsigned char b2 = data[i + 2];
            unsigned char b3 = data[i + 3];
            if (b1 < 0x90 || b1 > 0xBF || b2 < 0x80 || b2 > 0xBF || b3 < 0x80 || b3 > 0xBF) {
                return false;
            }
            i += 4;
        } else if (b0 >= 0xF1 && b0 <= 0xF3) {
            if (i + 3 >= len) {
                return false;
            }
            unsigned char b1 = data[i + 1];
            unsigned char b2 = data[i + 2];
            unsigned char b3 = data[i + 3];
            if (b1 < 0x80 || b1 > 0xBF || b2 < 0x80 || b2 > 0xBF || b3 < 0x80 || b3 > 0xBF) {
                return false;
            }
            i += 4;
        } else if (b0 == 0xF4) {
            // Reject code points above U+10FFFF.
            if (i + 3 >= len) {
                return false;
            }
            unsigned char b1 = data[i + 1];
            unsigned char b2 = data[i + 2];
            unsigned char b3 = data[i + 3];
            if (b1 < 0x80 || b1 > 0x8F || b2 < 0x80 || b2 > 0xBF || b3 < 0x80 || b3 > 0xBF) {
                return false;
            }
            i += 4;
        } else {
            return false;
        }
    }
    return true;
}

// Serializes an outbound request manually (zero-allocation) without snprintf overhead.
// When append_lf is true, appends RITSU_FRAME_DELIMITER for stream transports.
static bool ritsu_serialize_request(
    RitsuMessageType req_type,
    uint8_t mid,
    uint16_t cid,
    const RitsuExtraParam* extras,
    uint32_t extras_count,
    bool append_lf,
    char* out_buf,
    size_t out_buf_size,
    size_t* out_len) {
    if (!out_buf || !out_len) {
        return false;
    }
    if (mid > RITSU_MSG_ID_MAX || cid > RITSU_CLIENT_ID_MAX) {
        return false;
    }
    size_t min_buf_size = append_lf ? (RITSU_FRAME_LEN_MAX + 1) : (RITSU_MESSAGE_LEN_MAX + 1);
    if (out_buf_size < min_buf_size) {
        return false;
    }

    size_t pos = 0;

    // Append message type string.
    const char* type_str = ritsu_client_get_msg_str(req_type);
    size_t type_len      = strlen(type_str);
    if (pos + type_len > RITSU_MESSAGE_LEN_MAX) {
        return false;
    }
    memcpy(out_buf + pos, type_str, type_len);
    pos += type_len;

    // Append '@' and 1-digit message ID (0 ~ 9).
    if (pos + 2 > RITSU_MESSAGE_LEN_MAX) {
        return false;
    }
    out_buf[pos++] = '@';
    out_buf[pos++] = (char)('0' + mid);

    // Append ':' and 3-digit client ID (000 ~ 999).
    if (pos + 4 > RITSU_MESSAGE_LEN_MAX) {
        return false;
    }
    out_buf[pos++] = ':';
    out_buf[pos++] = (char)('0' + ((cid / 100) % 10));
    out_buf[pos++] = (char)('0' + ((cid / 10) % 10));
    out_buf[pos++] = (char)('0' + (cid % 10));

    // Append optional comma-separated extras while forbidding CR/LF characters.
    if (extras && extras_count > 0) {
        for (uint32_t i = 0; i < extras_count; i++) {
            size_t key_len = strlen(extras[i].key);
            size_t val_len = strlen(extras[i].value);
            if (ritsu_contains_line_break(extras[i].key, key_len) ||
                ritsu_contains_line_break(extras[i].value, val_len)) {
                return false;
            }
            size_t req_len = 1 + key_len + (val_len > 0 ? (1 + val_len) : 0);
            if (pos + req_len > RITSU_MESSAGE_LEN_MAX) {
                return false;
            }

            out_buf[pos++] = ',';
            memcpy(out_buf + pos, extras[i].key, key_len);
            pos += key_len;
            if (val_len > 0) {
                out_buf[pos++] = '=';
                memcpy(out_buf + pos, extras[i].value, val_len);
                pos += val_len;
            }
        }
    }

    // Append LF frame delimiter when targeting stream transports.
    if (append_lf) {
        out_buf[pos++] = RITSU_FRAME_DELIMITER;
    }

    out_buf[pos] = '\0';
    *out_len     = pos;
    return true;
}

// Parses a delimiter-free UTF-8 protocol message into out_msg without dynamic allocation.
static bool ritsu_parse_message(const char* raw_bytes, size_t raw_len, RitsuMessage* out_msg) {
    if (!out_msg) {
        return false;
    }

    // Clear the output structure to prevent residual data ("ghosts of the past").
    memset(out_msg, 0, sizeof(RitsuMessage));

    if (!raw_bytes || raw_len == 0 || raw_len > RITSU_MESSAGE_LEN_MAX) {
        return false;
    }
    if (memchr(raw_bytes, '\0', raw_len) != NULL) {
        return false;
    }
    if (ritsu_contains_line_break(raw_bytes, raw_len)) {
        return false;
    }
    if (!ritsu_is_valid_utf8((const unsigned char*)raw_bytes, raw_len)) {
        return false;
    }

    // Copy to a local buffer for in-place tokenization.
    char buf[RITSU_MESSAGE_LEN_MAX + 1];
    memcpy(buf, raw_bytes, raw_len);
    buf[raw_len] = '\0';

    // Split header and payload around the first ':'.
    char* colon = strchr(buf, ':');
    if (!colon) {
        return false;
    }
    *colon        = '\0';
    char* header  = buf;
    char* payload = colon + 1;

    // Parse header: message type and 1-digit ASCII message ID.
    {
        char* at = strchr(header, '@');
        if (!at) {
            return false;
        }
        *at            = '\0';
        char* type_str = header;
        char* mid_str  = at + 1;

        if (!ritsu_client_get_msg_type(type_str, &out_msg->mtype)) {
            return false;
        }
        if (mid_str[0] < '0' || mid_str[0] > '9' || mid_str[RITSU_MSG_ID_LEN] != '\0') {
            return false;
        }
        out_msg->mid = (uint8_t)(mid_str[0] - '0');
    }

    // Parse payload: 3-digit ASCII client ID and optional key/value extras.
    {
        char* next_comma = strchr(payload, ',');
        if (next_comma) {
            *next_comma = '\0';
        }

        // Validate exact 3-digit ASCII client ID with loop overflow protection.
        uint32_t cid_val = 0;
        for (size_t i = 0; i < RITSU_CLIENT_ID_LEN; i++) {
            char ch = payload[i];
            if (ch < '0' || ch > '9') {
                return false;
            }
            cid_val = cid_val * 10u + (uint32_t)(ch - '0');
            if (cid_val > RITSU_CLIENT_ID_MAX) {
                return false;
            }
        }
        if (payload[RITSU_CLIENT_ID_LEN] != '\0') {
            return false;
        }
        out_msg->cid = (uint16_t)cid_val;

        // Parse optional comma-separated extras, skipping empty tokens.
        out_msg->extras_count = 0;
        char* p               = next_comma ? next_comma + 1 : NULL;
        while (p && out_msg->extras_count < RITSU_MESSAGE_EXTRAS_MAX) {
            char* comma = strchr(p, ',');
            if (comma) {
                *comma = '\0';
            }
            if (*p == '\0') {
                p = comma ? comma + 1 : NULL;
                continue;
            }

            char* eq               = strchr(p, '=');
            RitsuExtraParam* param = &out_msg->extras[out_msg->extras_count];
            if (eq) {
                // Key and Value.
                *eq            = '\0';
                char* key      = p;
                char* val      = eq + 1;
                size_t key_len = strlen(key);
                size_t val_len = strlen(val);
                if (key_len >= RITSU_KEY_LEN_MAX || val_len >= RITSU_VAL_LEN_MAX) {
                    return false;
                }
                memcpy(param->key, key, key_len + 1);
                memcpy(param->value, val, val_len + 1);
            } else {
                // Key only.
                size_t key_len = strlen(p);
                if (key_len >= RITSU_KEY_LEN_MAX) {
                    return false;
                }
                memcpy(param->key, p, key_len + 1);
                param->value[0] = '\0';
            }
            out_msg->extras_count++;
            p = comma ? comma + 1 : NULL;
        }
    }

    return true;
}

// Outcome of one incremental LF-delimited stream decode step.
typedef enum {
    RITSU_DECODE_INCOMPLETE,
    RITSU_DECODE_MESSAGE,
    RITSU_DECODE_ERROR
} RitsuDecodeStatus;

// Attempts to decode one LF-delimited frame from rx_buf and updates *rx_len.
static RitsuDecodeStatus ritsu_stream_decode_step(char* rx_buf, size_t* rx_len, RitsuMessage* out_msg) {
    if (!rx_buf || !rx_len || !out_msg) {
        return RITSU_DECODE_ERROR;
    }

    char* nl = (*rx_len > 0) ? (char*)memchr(rx_buf, RITSU_FRAME_DELIMITER, *rx_len) : NULL;
    if (nl) {
        size_t payload_len = (size_t)(nl - rx_buf);
        size_t frame_len   = payload_len + 1;
        bool parsed        = ritsu_parse_message(rx_buf, payload_len, out_msg);

        // Shift any retained bytes from subsequent coalesced frames to buffer start.
        size_t remaining = *rx_len - frame_len;
        if (remaining > 0) {
            memmove(rx_buf, rx_buf + frame_len, remaining);
        }
        *rx_len = remaining;

        if (!parsed) {
            RITSU_LOG_WARN("invalid stream frame received, closing connection");
            return RITSU_DECODE_ERROR;
        }
        return RITSU_DECODE_MESSAGE;
    }

    // Reject frames that fill the maximum frame budget without an LF delimiter.
    if (*rx_len >= RITSU_FRAME_LEN_MAX) {
        *rx_len = 0;
        RITSU_LOG_WARN("invalid stream frame received, closing connection: frame exceeds maximum length of %d bytes", RITSU_FRAME_LEN_MAX);
        return RITSU_DECODE_ERROR;
    }

    return RITSU_DECODE_INCOMPLETE;
}

/* -------------------------------------------------------------------------- */
/* Platform Socket Helpers */

// Returns true if the last socket error indicates a receive/send timeout.
static inline bool ritsu_sock_err_is_timeout(void) {
#if defined(_WIN32)
    return WSAGetLastError() == WSAETIMEDOUT;
#else  /* defined(_WIN32) */
    return errno == EAGAIN || errno == EWOULDBLOCK;
#endif /* defined(_WIN32) */
}

// Returns true if the last socket error indicates an interrupted system call.
static inline bool ritsu_sock_err_is_interrupted(void) {
#if defined(_WIN32)
    return false;
#else  /* defined(_WIN32) */
    return errno == EINTR;
#endif /* defined(_WIN32) */
}

// Disables SIGPIPE on platforms that rely on SO_NOSIGPIPE instead of MSG_NOSIGNAL.
static inline void ritsu_socket_disable_sigpipe(RITSU_SOCKET sock) {
#if !defined(MSG_NOSIGNAL) && defined(SO_NOSIGPIPE)
    int no_sigpipe = 1;
    setsockopt(sock, SOL_SOCKET, SO_NOSIGPIPE, &no_sigpipe, sizeof(no_sigpipe));
#else  /* !defined(MSG_NOSIGNAL) && defined(SO_NOSIGPIPE) */
    (void)sock;
#endif /* !defined(MSG_NOSIGNAL) && defined(SO_NOSIGPIPE) */
}

// Applies a bounded blocking socket timeout (SO_RCVTIMEO or SO_SNDTIMEO).
static bool ritsu_socket_set_timeout(RITSU_SOCKET sock, int optname, double timeout_sec) {
    if (RITSU_SOCK_IS_INVALID(sock) || !ritsu_validate_timeout(timeout_sec)) {
        return false;
    }

    // Clamp to [1ms, 2147483s] to avoid 0ms infinite blocking and DWORD overflow.
    double valid_timeout = timeout_sec;
    if (valid_timeout < 0.001) {
        valid_timeout = 0.001;
    } else if (valid_timeout > 2147483.0) {
        valid_timeout = 2147483.0;
    }

#if defined(_WIN32)
    DWORD timeout_ms = (DWORD)(valid_timeout * 1000.0);
    if (timeout_ms == 0) {
        timeout_ms = 1;
    }
    return setsockopt(sock, SOL_SOCKET, optname, (const char*)&timeout_ms, sizeof(timeout_ms)) == 0;
#else  /* defined(_WIN32) */
    struct timeval tv;
    tv.tv_sec  = (time_t)valid_timeout;
    tv.tv_usec = (suseconds_t)((valid_timeout - (double)tv.tv_sec) * 1000000.0);
    if (tv.tv_usec >= 1000000) {
        tv.tv_sec += 1;
        tv.tv_usec -= 1000000;
    }
    if (tv.tv_sec == 0 && tv.tv_usec == 0) {
        tv.tv_usec = 1000;
    }
    return setsockopt(sock, SOL_SOCKET, optname, (const char*)&tv, sizeof(tv)) == 0;
#endif /* defined(_WIN32) */
}

// Connects a blocking stream socket with a strict timeout using platform non-blocking wait.
static bool ritsu_socket_connect_timeout(RITSU_SOCKET sock, const struct sockaddr* addr, socklen_t addrlen, double timeout_sec) {
    if (RITSU_SOCK_IS_INVALID(sock) || !addr || !ritsu_validate_timeout(timeout_sec)) {
        return false;
    }

    // Clamp to [1ms, 2147483s] to avoid 0ms polling and integer overflow.
    double clamped = timeout_sec;
    if (clamped < 0.001) {
        clamped = 0.001;
    } else if (clamped > 2147483.0) {
        clamped = 2147483.0;
    }

    bool connected = false;
#if defined(_WIN32)
    u_long nonblocking_on = 1;
    if (ioctlsocket(sock, FIONBIO, &nonblocking_on) == 0) {
        int res = connect(sock, addr, addrlen);
        if (res == 0) {
            connected = true;
        } else if (WSAGetLastError() == WSAEWOULDBLOCK) {
            struct timeval tv;
            tv.tv_sec  = (long)clamped;
            tv.tv_usec = (long)((clamped - (double)tv.tv_sec) * 1000000.0);
            if (tv.tv_sec == 0 && tv.tv_usec == 0) {
                tv.tv_usec = 1000;
            }
            fd_set write_fds, except_fds;
            FD_ZERO(&write_fds);
            FD_ZERO(&except_fds);
            FD_SET(sock, &write_fds);
            FD_SET(sock, &except_fds);
            int sel = select(0, NULL, &write_fds, &except_fds, &tv);
            if (sel > 0 && FD_ISSET(sock, &write_fds)) {
                int so_err        = 0;
                socklen_t err_len = (socklen_t)sizeof(so_err);
                if (getsockopt(sock, SOL_SOCKET, SO_ERROR, (char*)&so_err, &err_len) == 0 && so_err == 0) {
                    connected = true;
                }
            }
        }
        u_long nonblocking_off = 0;
        if (ioctlsocket(sock, FIONBIO, &nonblocking_off) != 0) {
            connected = false;
        }
    }
#else  /* defined(_WIN32) */
    int flags = fcntl(sock, F_GETFL, 0);
    if (flags >= 0 && fcntl(sock, F_SETFL, flags | O_NONBLOCK) == 0) {
        int res = connect(sock, addr, addrlen);
        if (res == 0) {
            connected = true;
        } else if (errno == EINPROGRESS) {
            double wait_start = ritsu_get_time_sec();
            while (1) {
                double remaining = clamped - (ritsu_get_time_sec() - wait_start);
                if (remaining <= 0.0) {
                    break;
                }
                int timeout_ms = (int)(remaining * 1000.0);
                if (timeout_ms <= 0) {
                    timeout_ms = 1;
                }
                struct pollfd pfd;
                memset(&pfd, 0, sizeof(pfd));
                pfd.fd     = sock;
                pfd.events = POLLOUT;
                int pr     = poll(&pfd, 1, timeout_ms);
                if (pr > 0) {
                    int so_err        = 0;
                    socklen_t err_len = (socklen_t)sizeof(so_err);
                    if (getsockopt(sock, SOL_SOCKET, SO_ERROR, &so_err, &err_len) == 0 && so_err == 0) {
                        connected = true;
                    }
                    break;
                }
                if (pr < 0 && errno == EINTR) {
                    continue;
                }
                break;
            }
        }
        if (fcntl(sock, F_SETFL, flags) < 0) {
            connected = false;
        }
    }
#endif /* defined(_WIN32) */

    return connected;
}

// Resolves host:port to an IPv4 sockaddr_in matching server transport conventions.
static bool ritsu_resolve_ipv4(const char* host, uint16_t port, int socktype, int protocol, struct sockaddr_in* out_addr) {
    if (!host || !out_addr) {
        return false;
    }

    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%u", (unsigned int)port);

    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family   = AF_INET;
    hints.ai_socktype = socktype;
    hints.ai_protocol = protocol;

    struct addrinfo* res = NULL;
    if (getaddrinfo(host, port_str, &hints, &res) != 0 || !res) {
        return false;
    }

    bool found = false;
    for (struct addrinfo* p = res; p != NULL; p = p->ai_next) {
        if (p->ai_family == AF_INET && p->ai_addrlen == sizeof(struct sockaddr_in)) {
            memcpy(out_addr, p->ai_addr, sizeof(struct sockaddr_in));
            found = true;
            break;
        }
    }
    freeaddrinfo(res);
    return found;
}

/* -------------------------------------------------------------------------- */
/* Internal Transport Layer */

// Outcome of sending a request through a transport.
typedef struct {
    bool ok;
    bool close_transport;
} RitsuSendOutcome;

/* -------------------------------------------------------------------------- */
/* UDP Transport */

// Resolves the target IPv4 address and binds an ephemeral UDP socket.
static bool ritsu_udp_connect(RitsuClient* client) {
    if (!ritsu_resolve_ipv4(client->endpoint.params.udp.host, client->endpoint.params.udp.port, SOCK_DGRAM, IPPROTO_UDP, &client->transport.udp.server_addr)) {
        RITSU_LOG_WARN("failed to resolve UDP endpoint %s:%u", client->endpoint.params.udp.host, (unsigned int)client->endpoint.params.udp.port);
        return false;
    }

    RITSU_SOCKET sock = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    if (RITSU_SOCK_IS_INVALID(sock)) {
        RITSU_LOG_WARN("failed to create UDP socket");
        return false;
    }

    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family      = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_ANY);
    addr.sin_port        = htons(0);
    if (bind(sock, (struct sockaddr*)&addr, sizeof(addr)) == RITSU_SOCKET_ERROR) {
        RITSU_LOG_WARN("failed to bind UDP socket");
        ritsu_closesocket(sock);
        return false;
    }

    client->sock = sock;
    return true;
}

// Drains pending datagrams from the UDP socket receive buffer.
static void ritsu_udp_clear_recv_buffer(RitsuClient* client) {
    if (!client || RITSU_SOCK_IS_INVALID(client->sock)) {
        return;
    }

    char junk[RITSU_MESSAGE_LEN_MAX];
#if defined(_WIN32)
    // Windows ioctlsocket cannot retrieve the previous state; toggle explicitly.
    u_long nonblocking_on = 1;
    if (ioctlsocket(client->sock, FIONBIO, &nonblocking_on) != 0) {
        RITSU_LOG_WARN("failed to set non-blocking mode");
        return;
    }
    while (recv(client->sock, junk, (ritsu_sock_len_t)sizeof(junk), 0) > 0) {
        RITSU_LOG_DEBUG("drop old recv msg");
    }
    u_long nonblocking_off = 0;
    ioctlsocket(client->sock, FIONBIO, &nonblocking_off);
#else  /* defined(_WIN32) */
    // POSIX fcntl allows saving and restoring the original socket flags.
    int flags = fcntl(client->sock, F_GETFL, 0);
    if (flags < 0) {
        RITSU_LOG_WARN("failed to get socket flags");
        return;
    }
    if (fcntl(client->sock, F_SETFL, flags | O_NONBLOCK) < 0) {
        RITSU_LOG_WARN("failed to set non-blocking mode");
        return;
    }
    while (recv(client->sock, junk, (ritsu_sock_len_t)sizeof(junk), 0) > 0) {
        RITSU_LOG_DEBUG("drop old recv msg");
    }
    fcntl(client->sock, F_SETFL, flags);
#endif /* defined(_WIN32) */
}

// Receives and parses one valid UDP response datagram before timeout_sec elapses.
static bool ritsu_udp_recv_response(
    RitsuClient* client,
    double wait_start,
    double timeout_sec,
    RitsuMessageType req_type,
    RitsuMessage* out_msg) {
#if RITSU_CLIENT_LOG_LEVEL < RITSU_CLIENT_LOG_LEVEL_WARN
    (void)req_type;
#endif
    char recv_buf[RITSU_MESSAGE_LEN_MAX];

    while (1) {
        // Enforce the remaining deadline before issuing the next blocking receive.
        double remaining = timeout_sec - (ritsu_get_time_sec() - wait_start);
        if (remaining <= 0.0) {
            RITSU_LOG_WARN("timeout, retrying... %s", ritsu_client_get_msg_str(req_type));
            return false;
        }
        ritsu_socket_set_timeout(client->sock, SO_RCVTIMEO, remaining);

        struct sockaddr_in from_addr;
        socklen_t from_len = (socklen_t)sizeof(from_addr);
        ritsu_sock_io_t n  = recvfrom(client->sock, recv_buf, (ritsu_sock_len_t)sizeof(recv_buf), 0, (struct sockaddr*)&from_addr, &from_len);
        if (n < 0) {
            if (ritsu_sock_err_is_timeout()) {
                RITSU_LOG_WARN("timeout, retrying... %s", ritsu_client_get_msg_str(req_type));
                return false;
            }
            // Ignore transient socket errors (e.g., EINTR or WSAECONNRESET on Windows) and retry.
            continue;
        }

        if (ritsu_parse_message(recv_buf, (size_t)n, out_msg)) {
            return true;
        }
        RITSU_LOG_WARN("failed to parse UDP response (%ld bytes)", (long)n);
    }
}

// Waits for a UDP response matching expected_mid and client->client_id before deadline.
static bool ritsu_udp_wait_for_matching_response(
    RitsuClient* client,
    double timeout_sec,
    RitsuMessageType req_type,
    uint8_t expected_mid,
    RitsuMessage* out_msg) {
    double wait_start = ritsu_get_time_sec();
    while (ritsu_udp_recv_response(client, wait_start, timeout_sec, req_type, out_msg)) {
        if (out_msg->mid == expected_mid && out_msg->cid == client->client_id) {
            RITSU_LOG_COMM_RECV(client, out_msg->mtype, expected_mid, ritsu_client_get_msg_str(req_type));
            return true;
        }

        // Discard delayed duplicates from earlier retries and keep waiting within the deadline.
        RITSU_LOG_WARN("<< mid/cid mismatch, expected MID:%u CID:%03u, actual MID:%u CID:%03u, discard and keep waiting",
                       (unsigned int)expected_mid,
                       (unsigned int)client->client_id,
                       (unsigned int)out_msg->mid,
                       (unsigned int)out_msg->cid);
    }
    return false;
}

// Sends a UDP request and retransmits on timeout up to retry_count times.
static RitsuSendOutcome ritsu_udp_send_request(
    RitsuClient* client,
    RitsuMessageType req_type,
    double timeout_sec,
    uint32_t retry_count,
    const RitsuExtraParam* extras,
    uint32_t extras_count,
    RitsuMessage* out_msg) {
    RitsuSendOutcome outcome = {false, false};

    if (!ritsu_validate_timeout(timeout_sec)) {
        RITSU_LOG_WARN("invalid timeout for %s: %f", ritsu_client_get_msg_str(req_type), timeout_sec);
        return outcome;
    }

    // Drain stale responses left over from earlier retries before sending.
    ritsu_udp_clear_recv_buffer(client);

    char send_buf[RITSU_MESSAGE_LEN_MAX + 1];
    size_t send_len = 0;
    if (!ritsu_serialize_request(req_type, client->message_id, client->client_id, extras, extras_count, false, send_buf, sizeof(send_buf), &send_len)) {
        RITSU_LOG_WARN("failed to create request for %s", ritsu_client_get_msg_str(req_type));
        return outcome;
    }

    bool timer_active = ritsu_timer_begin();
    for (uint32_t count = 0; count <= retry_count; count++) {
        RITSU_LOG_COMM_SEND_UDP(client, req_type, count, retry_count, timeout_sec);
        ritsu_sock_io_t n = sendto(client->sock, send_buf, (ritsu_sock_len_t)send_len, 0, (struct sockaddr*)&client->transport.udp.server_addr, (socklen_t)sizeof(client->transport.udp.server_addr));
        if (n < 0) {
            RITSU_LOG_WARN("failed to send UDP packet");
            break;
        }
        if (ritsu_udp_wait_for_matching_response(client, timeout_sec, req_type, client->message_id, out_msg)) {
            outcome.ok = true;
            break;
        }
    }
    ritsu_timer_end(timer_active);

    return outcome;
}

/* -------------------------------------------------------------------------- */
/* Stream Transport (TCP / UDS) */

// Resolves an IPv4 TCP endpoint, connects with timeout_sec, and enables TCP_NODELAY.
static bool ritsu_stream_connect_tcp(RitsuClient* client, double timeout_sec) {
    if (!ritsu_validate_timeout(timeout_sec)) {
        RITSU_LOG_WARN("invalid TCP connect timeout: %f", timeout_sec);
        return false;
    }

    struct sockaddr_in target_addr;
    if (!ritsu_resolve_ipv4(client->endpoint.params.tcp.host, client->endpoint.params.tcp.port, SOCK_STREAM, IPPROTO_TCP, &target_addr)) {
        RITSU_LOG_WARN("failed to resolve TCP endpoint %s:%u", client->endpoint.params.tcp.host, (unsigned int)client->endpoint.params.tcp.port);
        return false;
    }

    RITSU_SOCKET sock = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (RITSU_SOCK_IS_INVALID(sock)) {
        RITSU_LOG_WARN("failed to create TCP socket");
        return false;
    }

    // Connect with strict timeout enforcement.
    bool timer_active = ritsu_timer_begin();
    bool connected    = ritsu_socket_connect_timeout(sock, (struct sockaddr*)&target_addr, (socklen_t)sizeof(target_addr), timeout_sec);
    ritsu_timer_end(timer_active);

    if (!connected) {
        RITSU_LOG_WARN("failed to connect TCP endpoint %s:%u", client->endpoint.params.tcp.host, (unsigned int)client->endpoint.params.tcp.port);
        ritsu_closesocket(sock);
        return false;
    }

    // Enable TCP_NODELAY to avoid Nagle / delayed ACK jitter.
    int nodelay = 1;
    if (setsockopt(sock, IPPROTO_TCP, TCP_NODELAY, (const char*)&nodelay, sizeof(nodelay)) != 0) {
        RITSU_LOG_WARN("failed to enable TCP_NODELAY");
        ritsu_closesocket(sock);
        return false;
    }

    ritsu_socket_disable_sigpipe(sock);

    client->sock                    = sock;
    client->transport.stream.rx_len = 0;
    return true;
}

// Connects to a Unix Domain Socket (SOCK_STREAM) endpoint.
static bool ritsu_stream_connect_uds(RitsuClient* client) {
#if defined(_WIN32)
    (void)client;
    RITSU_LOG_WARN("UDS transport is only supported on Unix platforms");
    return false;
#else  /* defined(_WIN32) */
    const char* path = client->endpoint.params.uds.path;
    size_t path_len  = strlen(path);
    struct sockaddr_un addr;
    if (path_len == 0 || path_len >= sizeof(addr.sun_path)) {
        RITSU_LOG_WARN("invalid UDS path length: %s", path);
        return false;
    }

    RITSU_SOCKET sock = socket(AF_UNIX, SOCK_STREAM, 0);
    if (RITSU_SOCK_IS_INVALID(sock)) {
        RITSU_LOG_WARN("failed to create UDS socket");
        return false;
    }

    ritsu_socket_disable_sigpipe(sock);

    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, path, path_len + 1);
    if (connect(sock, (struct sockaddr*)&addr, (socklen_t)sizeof(addr)) == RITSU_SOCKET_ERROR) {
        RITSU_LOG_WARN("failed to connect UDS endpoint %s", path);
        ritsu_closesocket(sock);
        return false;
    }

    client->sock                    = sock;
    client->transport.stream.rx_len = 0;
    return true;
#endif /* defined(_WIN32) */
}

// Sends all bytes of data over the stream socket before timeout_sec elapses.
static bool ritsu_stream_send_all(RitsuClient* client, const char* data, size_t len, double timeout_sec) {
    double wait_start = ritsu_get_time_sec();
    size_t sent       = 0;

    while (sent < len) {
        double remaining = timeout_sec - (ritsu_get_time_sec() - wait_start);
        if (remaining <= 0.0) {
            RITSU_LOG_WARN("stream write timeout, closing connection");
            return false;
        }
        if (!ritsu_socket_set_timeout(client->sock, SO_SNDTIMEO, remaining)) {
            RITSU_LOG_WARN("failed to set stream write timeout");
            return false;
        }

        size_t chunk      = len - sent;
        ritsu_sock_io_t n = send(client->sock, data + sent, (ritsu_sock_len_t)chunk, RITSU_SEND_FLAGS);
        if (n < 0) {
            if (ritsu_sock_err_is_interrupted()) {
                continue;
            }
            RITSU_LOG_WARN("failed to send stream frame");
            return false;
        }
        if (n == 0) {
            RITSU_LOG_WARN("stream closed while writing");
            return false;
        }
        sent += (size_t)n;
    }

    return true;
}

// Reads more bytes from the stream socket into client->transport.stream.rx_buf within the deadline.
static bool ritsu_stream_fill_rx_buf(RitsuClient* client, double wait_start, double timeout_sec, RitsuMessageType req_type) {
#if RITSU_CLIENT_LOG_LEVEL < RITSU_CLIENT_LOG_LEVEL_WARN
    (void)req_type;
#endif
    size_t space = RITSU_FRAME_LEN_MAX - client->transport.stream.rx_len;
    if (space == 0) {
        return false;
    }

    while (1) {
        // Enforce the remaining deadline before issuing the next blocking read.
        double remaining = timeout_sec - (ritsu_get_time_sec() - wait_start);
        if (remaining <= 0.0) {
            RITSU_LOG_WARN("stream timeout for %s, closing connection", ritsu_client_get_msg_str(req_type));
            return false;
        }
        if (!ritsu_socket_set_timeout(client->sock, SO_RCVTIMEO, remaining)) {
            RITSU_LOG_WARN("failed to set stream read timeout");
            return false;
        }

        ritsu_sock_io_t n = recv(client->sock, client->transport.stream.rx_buf + client->transport.stream.rx_len, (ritsu_sock_len_t)space, 0);
        if (n < 0) {
            if (ritsu_sock_err_is_interrupted()) {
                continue;
            }
            if (ritsu_sock_err_is_timeout()) {
                RITSU_LOG_WARN("stream timeout for %s, closing connection", ritsu_client_get_msg_str(req_type));
                return false;
            }
            RITSU_LOG_WARN("stream read error for %s", ritsu_client_get_msg_str(req_type));
            return false;
        }
        if (n == 0) {
            RITSU_LOG_WARN("stream closed by peer (EOF) for %s", ritsu_client_get_msg_str(req_type));
            return false;
        }

        client->transport.stream.rx_len += (size_t)n;
        return true;
    }
}

// Reads and decodes one LF-delimited response frame from the stream before deadline.
static bool ritsu_stream_recv_response(
    RitsuClient* client,
    double wait_start,
    double timeout_sec,
    RitsuMessageType req_type,
    RitsuMessage* out_msg) {
    bool need_fill = (client->transport.stream.rx_len == 0);
    while (1) {
        // Fill buffer when empty or after an incomplete frame; otherwise decode retained coalesced bytes.
        if (need_fill && !ritsu_stream_fill_rx_buf(client, wait_start, timeout_sec, req_type)) {
            return false;
        }

        switch (ritsu_stream_decode_step(client->transport.stream.rx_buf, &client->transport.stream.rx_len, out_msg)) {
            case RITSU_DECODE_MESSAGE:
                return true;
            case RITSU_DECODE_ERROR:
                return false;
            case RITSU_DECODE_INCOMPLETE:
                need_fill = true;
                break;
        }
    }
}

// Waits for a single stream response matching expected_mid and client->client_id.
static bool ritsu_stream_wait_for_matching_response(
    RitsuClient* client,
    double timeout_sec,
    RitsuMessageType req_type,
    uint8_t expected_mid,
    RitsuMessage* out_msg) {
    double wait_start = ritsu_get_time_sec();
    if (!ritsu_stream_recv_response(client, wait_start, timeout_sec, req_type, out_msg)) {
        return false;
    }

    if (out_msg->mid == expected_mid && out_msg->cid == client->client_id) {
        RITSU_LOG_COMM_RECV(client, out_msg->mtype, expected_mid, ritsu_client_get_msg_str(req_type));
        return true;
    }

    // Reliable streams enforce strict 1-to-1 ordering; mismatch means desynchronization.
    RITSU_LOG_WARN("<< mid/cid mismatch on stream, expected MID:%u CID:%03u, actual MID:%u CID:%03u, closing connection",
                   (unsigned int)expected_mid,
                   (unsigned int)client->client_id,
                   (unsigned int)out_msg->mid,
                   (unsigned int)out_msg->cid);
    return false;
}

// Sends one LF-terminated request frame and waits for one matching response frame.
// Ignores retry_count; any failure signals the caller to close the connection immediately.
static RitsuSendOutcome ritsu_stream_send_request(
    RitsuClient* client,
    RitsuMessageType req_type,
    double timeout_sec,
    uint32_t retry_count,
    const RitsuExtraParam* extras,
    uint32_t extras_count,
    RitsuMessage* out_msg) {
    (void)retry_count;
    RitsuSendOutcome outcome = {false, true};

    if (!ritsu_validate_timeout(timeout_sec)) {
        RITSU_LOG_WARN("invalid timeout for %s: %f", ritsu_client_get_msg_str(req_type), timeout_sec);
        return outcome;
    }

    char frame_buf[RITSU_FRAME_LEN_MAX + 1];
    size_t frame_len = 0;
    if (!ritsu_serialize_request(req_type, client->message_id, client->client_id, extras, extras_count, true, frame_buf, sizeof(frame_buf), &frame_len)) {
        RITSU_LOG_WARN("failed to encode frame for %s", ritsu_client_get_msg_str(req_type));
        return outcome;
    }

    bool timer_active = ritsu_timer_begin();
    RITSU_LOG_COMM_SEND_STREAM(client, req_type, timeout_sec);
    if (ritsu_stream_send_all(client, frame_buf, frame_len, timeout_sec)) {
        if (ritsu_stream_wait_for_matching_response(client, timeout_sec, req_type, client->message_id, out_msg)) {
            outcome.ok              = true;
            outcome.close_transport = false;
        }
    }
    ritsu_timer_end(timer_active);

    return outcome;
}

/* -------------------------------------------------------------------------- */
/* Transport Factory & Dispatch */

// Opens the socket connection corresponding to client->endpoint.type.
static bool ritsu_transport_connect(RitsuClient* client, double timeout_sec) {
    switch (client->endpoint.type) {
        case RITSU_TRANSPORT_UDP:
            return ritsu_udp_connect(client);
        case RITSU_TRANSPORT_TCP:
            return ritsu_stream_connect_tcp(client, timeout_sec);
        case RITSU_TRANSPORT_UDS:
            return ritsu_stream_connect_uds(client);
        default:
            RITSU_LOG_WARN("unsupported transport type");
            return false;
    }
}

// Dispatches a request through the active UDP or stream transport implementation.
static RitsuSendOutcome ritsu_transport_send_request(
    RitsuClient* client,
    RitsuMessageType req_type,
    double timeout_sec,
    uint32_t retry_count,
    const RitsuExtraParam* extras,
    uint32_t extras_count,
    RitsuMessage* out_msg) {
    switch (client->endpoint.type) {
        case RITSU_TRANSPORT_UDP:
            return ritsu_udp_send_request(client, req_type, timeout_sec, retry_count, extras, extras_count, out_msg);
        case RITSU_TRANSPORT_TCP:
        case RITSU_TRANSPORT_UDS:
            return ritsu_stream_send_request(client, req_type, timeout_sec, retry_count, extras, extras_count, out_msg);
        default: {
            RitsuSendOutcome outcome = {false, true};
            return outcome;
        }
    }
}

// Closes the underlying transport socket and clears any buffered stream bytes.
static void ritsu_transport_close(RitsuClient* client) {
    if (!client) {
        return;
    }
    if (!RITSU_SOCK_IS_INVALID(client->sock)) {
        ritsu_closesocket(client->sock);
        client->sock = RITSU_INVALID_SOCKET;
    }
    if (client->endpoint.type == RITSU_TRANSPORT_TCP || client->endpoint.type == RITSU_TRANSPORT_UDS) {
        client->transport.stream.rx_len = 0;
    }
}

/* -------------------------------------------------------------------------- */
/* Public API Implementation: Endpoint */

// Creates a UDP endpoint specification.
RitsuEndpoint ritsu_endpoint_udp(const char* host, uint16_t port) {
    RitsuEndpoint ep;
    memset(&ep, 0, sizeof(ep));
    ep.type            = RITSU_TRANSPORT_UDP;
    ep.params.udp.port = port;
    if (host) {
        size_t host_len = strlen(host);
        if (host_len > 0 && host_len < sizeof(ep.params.udp.host)) {
            memcpy(ep.params.udp.host, host, host_len + 1);
        }
    }
    return ep;
}

// Creates a TCP endpoint specification.
RitsuEndpoint ritsu_endpoint_tcp(const char* host, uint16_t port) {
    RitsuEndpoint ep;
    memset(&ep, 0, sizeof(ep));
    ep.type            = RITSU_TRANSPORT_TCP;
    ep.params.tcp.port = port;
    if (host) {
        size_t host_len = strlen(host);
        if (host_len > 0 && host_len < sizeof(ep.params.tcp.host)) {
            memcpy(ep.params.tcp.host, host, host_len + 1);
        }
    }
    return ep;
}

// Creates a Unix Domain Socket (SOCK_STREAM, Unix only) endpoint specification.
RitsuEndpoint ritsu_endpoint_uds(const char* path) {
    RitsuEndpoint ep;
    memset(&ep, 0, sizeof(ep));
    ep.type = RITSU_TRANSPORT_UDS;
    if (path) {
        size_t path_len = strlen(path);
        if (path_len > 0 && path_len < sizeof(ep.params.uds.path)) {
            memcpy(ep.params.uds.path, path, path_len + 1);
        }
    }
    return ep;
}

/* -------------------------------------------------------------------------- */
/* Public API Implementation: Ritsu Client */

/* Internal Client Helpers */

// Closes the active transport and marks the client disconnected.
static void ritsu_client_close_transport(RitsuClient* client) {
    if (!client) {
        return;
    }
    ritsu_transport_close(client);
    client->connected = false;
}

// Advances message_id, delegates sending to the active transport, and closes when required.
static bool ritsu_client_send_request(
    RitsuClient* client,
    RitsuMessageType req_type,
    double timeout_sec,
    uint32_t retry_count,
    const RitsuExtraParam* extras,
    uint32_t extras_count,
    RitsuMessage* out_msg) {
    if (!client || !out_msg) {
        return false;
    }
    if (RITSU_SOCK_IS_INVALID(client->sock)) {
        RITSU_LOG_WARN("invalid transport");
        ritsu_message_init_error(out_msg, client->client_id, client->message_id);
        return false;
    }

    // Advance message ID modulo 10 before sending the next request.
    client->message_id = (uint8_t)((client->message_id + 1) % 10);

    RitsuSendOutcome outcome = ritsu_transport_send_request(client, req_type, timeout_sec, retry_count, extras, extras_count, out_msg);
    if (outcome.ok) {
        return true;
    }

    if (outcome.close_transport) {
        // Desynchronized stream sockets must be closed immediately.
        ritsu_client_close_transport(client);
    }
    ritsu_message_init_error(out_msg, client->client_id, client->message_id);
    return false;
}

// Initializes a RitsuClientConfig with defaults tailored to the given endpoint transport.
bool ritsu_client_config_init(RitsuClientConfig* config, const RitsuEndpoint* endpoint, double interval_sec, double startup_wait_sec) {
    if (!config || !endpoint) {
        return false;
    }
    memset(config, 0, sizeof(RitsuClientConfig));

    switch (endpoint->type) {
        case RITSU_TRANSPORT_UDP: {
            double count_startup = startup_wait_sec / RITSU_TIMEOUT_SEC_READY_STARTUP_DEFAULT;
            uint32_t startup_retries;
            if (!(count_startup > 0.0) || ((count_startup - count_startup) != 0.0)) {
                startup_retries = 0;
            } else if (count_startup >= (double)UINT32_MAX) {
                startup_retries = UINT32_MAX;
            } else {
                startup_retries = (uint32_t)count_startup;
            }

            config->timeout_sec_join          = RITSU_TIMEOUT_SEC_UDP_DEFAULT;
            config->retry_count_join          = 5;
            config->timeout_sec_ready_startup = RITSU_TIMEOUT_SEC_READY_STARTUP_DEFAULT;
            config->retry_count_ready_startup = startup_retries;
            config->timeout_sec_ready         = interval_sec * 2.2;
            config->retry_count_ready         = 3;
            config->timeout_sec_done          = RITSU_TIMEOUT_SEC_UDP_DEFAULT;
            config->retry_count_done          = 5;
            config->timeout_sec_exit          = RITSU_TIMEOUT_SEC_UDP_DEFAULT;
            config->retry_count_exit          = 5;
            return true;
        }
        case RITSU_TRANSPORT_TCP:
        case RITSU_TRANSPORT_UDS:
            config->timeout_sec_join          = RITSU_TIMEOUT_SEC_STREAM_DEFAULT;
            config->retry_count_join          = 0;
            config->timeout_sec_ready_startup = startup_wait_sec;
            config->retry_count_ready_startup = 0;
            config->timeout_sec_ready         = interval_sec * 2.2;
            config->retry_count_ready         = 0;
            config->timeout_sec_done          = RITSU_TIMEOUT_SEC_STREAM_DEFAULT;
            config->retry_count_done          = 0;
            config->timeout_sec_exit          = RITSU_TIMEOUT_SEC_STREAM_DEFAULT;
            config->retry_count_exit          = 0;
            return true;
        default:
            return false;
    }
}

// Initializes the client instance with default configurations for the given endpoint.
bool ritsu_client_init(RitsuClient* client, const RitsuEndpoint* endpoint, uint16_t client_id, double interval_sec, double startup_wait_sec) {
    RitsuClientConfig config;
    if (!ritsu_client_config_init(&config, endpoint, interval_sec, startup_wait_sec)) {
        return false;
    }
    return ritsu_client_init_with_config(client, endpoint, client_id, &config);
}

// Initializes the client instance with custom configurations for the given endpoint.
bool ritsu_client_init_with_config(RitsuClient* client, const RitsuEndpoint* endpoint, uint16_t client_id, const RitsuClientConfig* config) {
    if (!client) {
        return false;
    }
    memset(client, 0, sizeof(RitsuClient));
    client->sock = RITSU_INVALID_SOCKET;

    if (!endpoint || !config) {
        return false;
    }

    // Validate that the endpoint string is non-empty and NUL-terminated.
    switch (endpoint->type) {
        case RITSU_TRANSPORT_UDP:
            if (endpoint->params.udp.host[0] == '\0' ||
                memchr(endpoint->params.udp.host, '\0', sizeof(endpoint->params.udp.host)) == NULL) {
                return false;
            }
            break;
        case RITSU_TRANSPORT_TCP:
            if (endpoint->params.tcp.host[0] == '\0' ||
                memchr(endpoint->params.tcp.host, '\0', sizeof(endpoint->params.tcp.host)) == NULL) {
                return false;
            }
            break;
        case RITSU_TRANSPORT_UDS:
            if (endpoint->params.uds.path[0] == '\0' ||
                memchr(endpoint->params.uds.path, '\0', sizeof(endpoint->params.uds.path)) == NULL) {
                return false;
            }
            break;
        default:
            return false;
    }

    client->endpoint   = *endpoint;
    client->client_id  = client_id;
    client->config     = *config;
    client->connected  = false;
    client->startup    = true;
    client->message_id = 0;

#if defined(_WIN32)
    WSADATA wsaData;
    if (WSAStartup(MAKEWORD(2, 2), &wsaData) != 0) {
        return false;
    }
    client->wsa_initialized = true;
#endif /* defined(_WIN32) */

    return true;
}

// Cleans up resources allocated for the client instance.
void ritsu_client_cleanup(RitsuClient* client) {
    if (!client) {
        return;
    }

    ritsu_client_close_transport(client);

#if defined(_WIN32)
    if (client->wsa_initialized) {
        WSACleanup();
        client->wsa_initialized = false;
    }
#endif /* defined(_WIN32) */
}

// Returns whether the client currently holds an active connection to the server.
bool ritsu_client_is_connected(const RitsuClient* client) {
    return client ? client->connected : false;
}

// Opens the transport connection and sends a JOIN message to the server.
bool ritsu_client_join(RitsuClient* client) {
    if (!client) {
        return false;
    }
    if (client->connected) {
        RITSU_LOG_WARN("already joined, skip");
        return true;
    }

    if (!RITSU_SOCK_IS_INVALID(client->sock)) {
        ritsu_client_close_transport(client);
    }

    if (!ritsu_transport_connect(client, client->config.timeout_sec_join)) {
#if RITSU_CLIENT_LOG_LEVEL >= RITSU_CLIENT_LOG_LEVEL_ERROR
        char ep_buf[RITSU_PATH_LEN_MAX + 32];
        ritsu_format_endpoint(client, ep_buf, sizeof(ep_buf));
        RITSU_LOG_ERROR("failed to connect %s", ep_buf);
#endif
        return false;
    }

    // Send JOIN request with protocol version.
    RitsuExtraParam extras[1];
    memset(extras, 0, sizeof(extras));
    memcpy(extras[0].key, "version", 8);
    memcpy(extras[0].value, RITSU_PROTOCOL_VERSION, strlen(RITSU_PROTOCOL_VERSION) + 1);

    RitsuMessage resp;
    bool sent = ritsu_client_send_request(
        client,
        RITSU_MSG_JOIN,
        client->config.timeout_sec_join,
        client->config.retry_count_join,
        extras,
        1,
        &resp);
    if (sent && resp.mtype == RITSU_MSG_JOINED) {
        client->connected = true;
        client->startup   = true;
#if RITSU_CLIENT_LOG_LEVEL >= RITSU_CLIENT_LOG_LEVEL_DEBUG
        const char* ver_str = ritsu_client_get_extra(&resp, "version");
        RITSU_LOG_DEBUG("joined successfully (version=%s)", ver_str ? ver_str : "unknown");
#endif
        return true;
    }

    // Release the transport on join rejection or failure.
    ritsu_client_close_transport(client);
#if RITSU_CLIENT_LOG_LEVEL >= RITSU_CLIENT_LOG_LEVEL_ERROR
    const char* reason_str = ritsu_client_get_extra(&resp, "reason");
    RITSU_LOG_ERROR("failed to join: %s (reason=%s)", ritsu_client_get_msg_str(resp.mtype), reason_str ? reason_str : "N/A");
#endif
    return false;
}

// Sends an EXIT message to the server and closes the transport connection.
void ritsu_client_exit(RitsuClient* client) {
    if (!client) {
        return;
    }
    if (!client->connected || RITSU_SOCK_IS_INVALID(client->sock)) {
        RITSU_LOG_DEBUG("not connected, skip");
        return;
    }

    RitsuMessage resp;
    (void)ritsu_client_send_request(
        client,
        RITSU_MSG_EXIT,
        client->config.timeout_sec_exit,
        client->config.retry_count_exit,
        NULL,
        0,
        &resp);
    ritsu_client_close_transport(client);
}

// Sends a READY message and waits for the next execution command.
bool ritsu_client_wait_next(RitsuClient* client, RitsuMessage* out_msg) {
    if (!client || !out_msg) {
        return false;
    }

    // Pre-set default error message (fallback for non-connected or failure).
    ritsu_message_init_error(out_msg, client->client_id, client->message_id);

    if (!client->connected || RITSU_SOCK_IS_INVALID(client->sock)) {
        RITSU_LOG_ERROR("wait_next called before connected");
        return false;
    }

    double timeout_sec   = client->startup ? client->config.timeout_sec_ready_startup : client->config.timeout_sec_ready;
    uint32_t retry_count = client->startup ? client->config.retry_count_ready_startup : client->config.retry_count_ready;

    bool success    = ritsu_client_send_request(client, RITSU_MSG_READY, timeout_sec, retry_count, NULL, 0, out_msg);
    client->startup = false;

    return success;
}

// Sends a DONE message to the server to notify execution completion.
bool ritsu_client_notify_done(RitsuClient* client, RitsuMessage* out_msg) {
    if (!client || !out_msg) {
        return false;
    }

    // Pre-set default error message.
    ritsu_message_init_error(out_msg, client->client_id, client->message_id);

    if (!client->connected || RITSU_SOCK_IS_INVALID(client->sock)) {
        RITSU_LOG_ERROR("notify_done called before connected");
        return false;
    }

    bool success = ritsu_client_send_request(
        client,
        RITSU_MSG_DONE,
        client->config.timeout_sec_done,
        client->config.retry_count_done,
        NULL,
        0,
        out_msg);
    return success;
}

// Retrieves the value of a specific extra parameter key from the message.
const char* ritsu_client_get_extra(const RitsuMessage* msg, const char* key) {
    if (!msg || !key) {
        return NULL;
    }
    for (uint32_t i = 0; i < msg->extras_count; i++) {
        if (strcmp(msg->extras[i].key, key) == 0) {
            return msg->extras[i].value;
        }
    }
    return NULL;
}

// Maps RitsuMessageType values to their string representations.
const char* ritsu_client_get_msg_str(RitsuMessageType mtype) {
    // clang-format off
    switch (mtype) {
        case RITSU_MSG_JOIN:   return RITSU_STR_JOIN;
        case RITSU_MSG_READY:  return RITSU_STR_READY;
        case RITSU_MSG_DONE:   return RITSU_STR_DONE;
        case RITSU_MSG_EXIT:   return RITSU_STR_EXIT;
        case RITSU_MSG_JOINED: return RITSU_STR_JOINED;
        case RITSU_MSG_START:  return RITSU_STR_START;
        case RITSU_MSG_OK:     return RITSU_STR_OK;
        case RITSU_MSG_SKIP:   return RITSU_STR_SKIP;
        case RITSU_MSG_LATE:   return RITSU_STR_LATE;
        case RITSU_MSG_ERROR:  return RITSU_STR_ERROR;
        default:               return "UNKNOWN";
    }
    // clang-format on
}

// Maps string representations to their corresponding RitsuMessageType values.
bool ritsu_client_get_msg_type(const char* type_str, RitsuMessageType* out_mtype) {
    if (!type_str || !out_mtype) {
        return false;
    }
    // clang-format off
    if (strcmp(type_str, RITSU_STR_JOIN) == 0)        *out_mtype = RITSU_MSG_JOIN;
    else if (strcmp(type_str, RITSU_STR_READY) == 0)  *out_mtype = RITSU_MSG_READY;
    else if (strcmp(type_str, RITSU_STR_DONE) == 0)   *out_mtype = RITSU_MSG_DONE;
    else if (strcmp(type_str, RITSU_STR_EXIT) == 0)   *out_mtype = RITSU_MSG_EXIT;
    else if (strcmp(type_str, RITSU_STR_JOINED) == 0) *out_mtype = RITSU_MSG_JOINED;
    else if (strcmp(type_str, RITSU_STR_START) == 0)  *out_mtype = RITSU_MSG_START;
    else if (strcmp(type_str, RITSU_STR_OK) == 0)     *out_mtype = RITSU_MSG_OK;
    else if (strcmp(type_str, RITSU_STR_SKIP) == 0)   *out_mtype = RITSU_MSG_SKIP;
    else if (strcmp(type_str, RITSU_STR_LATE) == 0)   *out_mtype = RITSU_MSG_LATE;
    else if (strcmp(type_str, RITSU_STR_ERROR) == 0)  *out_mtype = RITSU_MSG_ERROR;
    else return false;
    // clang-format on
    return true;
}

#endif /* RITSU_CLIENT_IMPLEMENTATION */
