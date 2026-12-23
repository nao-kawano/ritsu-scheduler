# Copyright 2026 Naoyuki Kawano
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.
# ==============================================================================
import datetime
from enum import Enum, IntEnum
import socket
import sys
import time

PACKET_FORMAT: str = "{}@{:d}:{:03d}"
PACKET_ENCODING: str = "utf-8"


class LogLevel(IntEnum):
    """
    Log level enum for controlling client library output.
    """
    OFF = 0
    ERROR = 1
    WARN = 2
    DEBUG = 3


class RequestType(Enum):
    """
    Enum representing the types of requests the client can send.
    """
    JOIN = "JOIN"  # Request to join the server.
    READY = "READY"  # Request to indicate the client is ready for the next task.
    DONE = "DONE"  # Request to indicate the client has completed the task.
    EXIT = "EXIT"  # Request to exit the server.


class ResponseType(Enum):
    """
    Enum representing the types of responses the server can send.
    """
    JOINED = "JOINED"  # Response indicating successful join.
    START = "START"  # Response indicating the process should start.
    OK = "OK"  # Response indicating success for DONE or EXIT.
    SKIP = "SKIP"  # Response indicating the task should be skipped.
    LATE = "LATE"  # Response indicating the process is too late.
    ERROR = "ERROR"  # Response indicating an error occurred.

    @classmethod
    def from_str(cls, string_value: str) -> "ResponseType":
        """
        Convert a string value to a ResponseType enum member.
        Args:
            string_value (str): The string value to convert.
        Returns:
            ResponseType: The corresponding ResponseType enum member.
        Raises:
            ValueError: If the string value does not match any ResponseType.
        """
        try:
            return ResponseType(string_value)
        except ValueError:
            raise ValueError(f"Invalid ResponseType: {string_value}")


class Config:
    """
    Configuration class for the RitsuClient.
    """
    PACKET_SIZE: int = 512  # Size of the packets used for communication.

    # Retry time for JOIN request in seconds.
    RETRY_SEC_JOIN: float = 0.003
    # Retry count for JOIN request.
    RETRY_COUNT_JOIN: int = 5

    # Retry time for READY request during startup in seconds.
    RETRY_SEC_READY_STARTUP: float = 5.000
    # Retry count for READY request during startup. Set in __init__.
    RETRY_COUNT_READY_STARTUP: int = 0

    # Retry time for READY request in seconds. Set in __init__. Default is interval_sec * 2.2.
    RETRY_SEC_READY: float = 0.000
    # Retry count for READY request.
    RETRY_COUNT_READY: int = 3

    # Retry time for DONE request in seconds.
    RETRY_SEC_DONE: float = 0.003
    # Retry count for DONE request.
    RETRY_COUNT_DONE: int = 5

    # Retry time for EXIT request in seconds.
    RETRY_SEC_EXIT: float = 0.003
    # Retry count for EXIT request.
    RETRY_COUNT_EXIT: int = 5

    def __init__(self, interval_sec: float, startup_wait_sec: float, retry_sec: float | None = None, retry_count: int | None = None) -> None:
        """
        Initialize the Config object.
        Args:
            interval_sec (float): The expected execution interval in seconds.
            startup_wait_sec (float): The startup wait time in seconds.
            retry_sec (float, optional): The retransmission interval in seconds.
            retry_count (int, optional): The number of retries.
        """
        self.RETRY_COUNT_READY_STARTUP = int(
            startup_wait_sec / self.RETRY_SEC_READY_STARTUP)
        # with margin (2.2x to handle skipped cycles + dependency wait)
        self.RETRY_SEC_READY = interval_sec * 2.2
        if retry_sec is not None:
            self.RETRY_SEC_JOIN = retry_sec
            self.RETRY_SEC_DONE = retry_sec
            self.RETRY_SEC_EXIT = retry_sec
        if retry_count is not None:
            self.RETRY_COUNT_JOIN = retry_count
            self.RETRY_COUNT_DONE = retry_count
            self.RETRY_COUNT_EXIT = retry_count


class RitsuClient:
    """
    A client for the Ritsu.
    """

    def __init__(self, host: str, port: int, client_id: int, interval_sec: float, startup_wait_sec: float, retry_sec: float | None = None, retry_count: int | None = None, log_level: LogLevel = LogLevel.WARN) -> None:
        """
        Initialize the RitsuClient object.
        Args:
            host (str): The host address of the server.
            port (int): The port number of the server.
            client_id (int): The ID of the client.
            interval_sec (float): The expected execution interval in seconds.
            startup_wait_sec (float): The startup wait time in seconds.
            retry_sec (float, optional): The retransmission interval in seconds.
            retry_count (int, optional): The number of retries.
            log_level (LogLevel, optional): The log level for internal logging. Defaults to LogLevel.WARN.
        """
        self.host: str = host
        self.port: int = port
        self.client_id: int = client_id
        self.config: Config = Config(interval_sec, startup_wait_sec, retry_sec, retry_count)
        self.sock: socket.socket | None = None
        self.connected: bool = False
        self.startup: bool = True
        self.message_id: int = 0
        self.log_level: LogLevel = log_level

    def _log(self, level: LogLevel, level_name: str, message: str) -> None:
        """
        Internal logger that outputs to stderr if the configured log level permits.
        Args:
            level (LogLevel): The log level of this message.
            level_name (str): The string representation of the level (e.g. ERROR, WARN, DEBUG).
            message (str): The log message body.
        """
        if self.log_level >= level:
            now = datetime.datetime.now()
            timestamp = now.strftime("%H:%M:%S.%f")[:-3]
            print(f"{timestamp} [{level_name}] {message}", file=sys.stderr)

    def _log_error(self, message: str) -> None:
        """Log an error message to stderr."""
        self._log(LogLevel.ERROR, "ERROR", message)

    def _log_warn(self, message: str) -> None:
        """Log a warning message to stderr."""
        self._log(LogLevel.WARN, "WARN", message)

    def _log_debug(self, message: str) -> None:
        """Log a debug message to stderr."""
        self._log(LogLevel.DEBUG, "DEBUG", message)

    def join(self) -> bool:
        """
        Join to the Ritsu server.
        Returns:
            bool: True if the join was successful, False otherwise.
        """
        if self.connected:
            self._log_warn("already joined, skip")
            return True
        else:
            try:
                self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                self.sock.bind(("0.0.0.0", 0))
            except Exception as e:
                self._log_error(f"failed to bind socket: {e}")
                return False
            resp_type, extras = self._send_request(RequestType.JOIN,
                                                   self.config.RETRY_SEC_JOIN,
                                                   self.config.RETRY_COUNT_JOIN,
                                                   extras={"version": "1"})
            if resp_type == ResponseType.JOINED:
                self.connected = True
                self.startup = True
                self._log_debug(f"joined successfully (version={extras.get('version', 'unknown')})")
                return True
            else:
                self._log_error(
                    f"failed to join: {resp_type.value} (reason={extras.get('reason', 'N/A')})")
                return False

    def exit(self) -> None:
        """
        Exit from the Ritsu server.
        """
        if not self.connected:
            self._log_warn("not connected, skip")
        else:
            _ = self._send_request(RequestType.EXIT,
                                   self.config.RETRY_SEC_EXIT,
                                   self.config.RETRY_COUNT_EXIT)
            if self.sock is not None:
                self.sock.close()
                self.sock = None
            self.connected = False

    def wait_next(self) -> tuple[ResponseType, dict[str, str]]:
        """
        Wait for the next process timing from the server.
        Returns:
            Tuple[ResponseType, dict[str, str]]: The response type and extras from the server.
        Raises:
            RuntimeError: If the client is not connected.
        """
        if not self.connected:
            raise RuntimeError("wait_next called before connected")

        timeout_sec = self.config.RETRY_SEC_READY_STARTUP if self.startup else self.config.RETRY_SEC_READY
        retry_count = self.config.RETRY_COUNT_READY_STARTUP if self.startup else self.config.RETRY_COUNT_READY

        resp_type, extras = self._send_request(RequestType.READY, timeout_sec, retry_count)
        self.startup = False

        return resp_type, extras

    def notify_done(self) -> ResponseType:
        """
        Notify the server that the task is done.
        Returns:
            ResponseType: The response type from the server.
        Raises:
            RuntimeError: If the client is not connected.
        """
        if not self.connected:
            raise RuntimeError("notify_done called before connected")
        resp_type, _ = self._send_request(RequestType.DONE,
                                          self.config.RETRY_SEC_DONE,
                                          self.config.RETRY_COUNT_DONE)
        return resp_type

    def _send_request(self, req_type: RequestType, timeout_sec: float, retry_count: int, extras: dict[str, str] | None = None) -> tuple[ResponseType, dict[str, str]]:
        """
        Send a request to the server and handle the response.
        Args:
            req_type (RequestType): The type of request to send.
            timeout_sec (float): The timeout in seconds for the request.
            retry_count (int): The number of times to retry the request.
            extras (dict[str, str], optional): Extra information to include in the request.
        Returns:
            Tuple[ResponseType, dict[str, str]]: The response type and extras from the server.
        """
        sock = self.sock
        if sock is None:
            raise RuntimeError("socket is not initialized")
        self._clear_recv_buffer()
        ret_resp_type: ResponseType = ResponseType.ERROR
        ret_extras: dict[str, str] = {}
        packet: bytes = self._create_packet(req_type, extras)
        for count in range(1 + retry_count):
            self._log_debug(
                f">> send {req_type.value} CID:{self.client_id:03d} MID:{self.message_id} ({count+1}/{1+retry_count}) t/o={timeout_sec:.3f}s")
            sock.sendto(packet, (self.host, self.port))
            res = self._wait_for_matching_response(timeout_sec, req_type, self.message_id)
            if res is not None:
                ret_resp_type, ret_extras = res
                break
        return ret_resp_type, ret_extras

    def _wait_for_matching_response(self, timeout_sec: float, req_type: RequestType, expected_mid: int) -> tuple[ResponseType, dict[str, str]] | None:
        """
        Wait for a response that matches the expected MessageID and ClientID.
        Args:
            timeout_sec (float): The timeout in seconds.
            req_type (RequestType): The type of request waiting for response.
            expected_mid (int): The expected MessageID.
        Returns:
            Tuple[ResponseType, dict[str, str]] | None: The matching ResponseType and extras or None if timeout.
        """
        sock = self.sock
        if sock is None:
            raise RuntimeError("socket is not initialized")
        wait_start = time.time()
        while True:
            elapsed = time.time() - wait_start
            if elapsed >= timeout_sec:
                self._log_warn(f"timeout, retrying... {req_type.value}")
                return None
            remaining = timeout_sec - elapsed
            sock.settimeout(remaining)
            try:
                data, _ = sock.recvfrom(self.config.PACKET_SIZE)
                resp_type, resp_id, resp_cid, extras = self._parse_packet(data)
                if resp_id == expected_mid and resp_cid == self.client_id:
                    self._log_debug(
                        f"<< recv {resp_type.value} for {req_type.value} CID:{self.client_id:03d} MID:{expected_mid}")
                    return resp_type, extras
                self._log_warn(
                    f"<< mid/cid mismatch, expected MID:{expected_mid} CID:{self.client_id:03d}, actual MID:{resp_id} CID:{resp_cid:03d}, discard and keep waiting")
            except socket.timeout:
                self._log_warn(f"timeout, retrying... {req_type.value}")
                return None
            except Exception as e:
                # If parse error or other error, keep waiting
                self._log_warn(f"parse error: {e}")
                continue

    def _create_packet(self, request: RequestType, extras: dict[str, str] | None = None) -> bytes:
        """
        Create a packet to send to the server.
        Args:
            request (RequestType): The type of request to create the packet for.
            extras (dict[str, str], optional): Extra information to include in the request.
        Returns:
            bytes: The encoded packet.
        """
        self.message_id = (self.message_id + 1) % 10  # update message_id before send.
        packet_str: str = PACKET_FORMAT.format(request.value, self.message_id, self.client_id)

        if extras:
            for k, v in extras.items():
                if v:
                    packet_str += f",{k}={v}"
                else:
                    packet_str += f",{k}"

        return packet_str.encode(PACKET_ENCODING)

    def _parse_packet(self, data: bytes) -> tuple[ResponseType, int, int, dict[str, str]]:
        """
        Parse a packet received from the server.
        Args:
            data (bytes): The data received from the server.
        Returns:
            Tuple[ResponseType, int, int, dict[str, str]]: A tuple containing the response type, message ID, client ID, and extras.
        Raises:
            ValueError: If the packet format is invalid.
        """
        packet_str: str = data.decode(encoding=PACKET_ENCODING)
        parts = packet_str.split(":", maxsplit=1)
        if len(parts) != 2:
            raise ValueError(f"Invalid format, separator(:) not found: {packet_str}")
        # -- header
        headers = parts[0].split("@", maxsplit=1)
        if len(headers) != 2:
            raise ValueError(f"Invalid format, separator(@) not found: {parts[0]}")
        resp_type = ResponseType.from_str(headers[0])
        resp_id = int(headers[1])
        if resp_id < 0 or resp_id > 9:  # message id must be 1 digit.
            raise ValueError(f"Invalid message id {parts[0]}")
        # -- payload
        bodies = parts[1].split(",")
        if len(bodies[0]) != 3:  # client id must be 3-digit.
            raise ValueError(f"Invalid client id {parts[1]}")
        client_id = int(bodies[0])
        # -- extras
        extras = {}
        for extra_str in bodies[1:]:
            if not extra_str:
                continue
            if "=" in extra_str:
                k, v = extra_str.split("=", maxsplit=1)
                extras[k] = v
            else:
                extras[extra_str] = ""

        return (resp_type, resp_id, client_id, extras)

    def _clear_recv_buffer(self) -> None:
        """Clears the receive buffer by reading and discarding any data present.

        This method is used to ensure that the buffer is empty before
        performing a new operation, preventing interference from stale data.
        """
        sock = self.sock
        if sock is None:
            raise RuntimeError("socket is not initialized")
        sock.setblocking(False)
        while True:
            try:
                _, _ = sock.recvfrom(self.config.PACKET_SIZE)
            except (BlockingIOError, socket.error):
                break
        sock.setblocking(True)


if __name__ == "__main__":
    # Example usage:
    import argparse

    def sample_log(message: str) -> None:
        now = datetime.datetime.now()
        timestamp = now.strftime("%H:%M:%S.%f")[:-3]
        print(f"{timestamp} {message}", file=sys.stderr)

    parser = argparse.ArgumentParser(description="Ritsu client with argparse")
    parser.add_argument("--host", type=str, default="127.0.0.1", help="Host address")
    parser.add_argument("--port", type=int, default=7878, help="Port number")
    parser.add_argument("--client-id", type=int, default=1, help="Client ID: 0~999")
    parser.add_argument("--interval-sec", type=float, default=2.0,
                        help="Execution interval (sec): 2.0 if interval=2, cycle_time=1.0")
    parser.add_argument("--startup-wait-sec", type=float, default=60.0,
                        help="Startup wait time (sec)")
    parser.add_argument("--proc-time-sec", type=float, default=0.4,
                        help="Simulated process time (sec)")
    parser.add_argument("--proc-count", type=int, default=5,
                        help="max run count (times)")
    parser.add_argument("--log-level", type=str, default="warn",
                        choices=["off", "error", "warn", "debug"],
                        help="Log level: off, error, warn, debug (default: warn)")
    args = parser.parse_args()

    PROC_COUNT_MAX: int = args.proc_count
    proc_count: int = 0

    log_level = LogLevel[args.log_level.upper()]
    client: RitsuClient = RitsuClient(
        args.host,
        args.port,
        args.client_id,
        args.interval_sec,
        args.startup_wait_sec,
        log_level=log_level,
    )

    joined: bool = client.join()
    if not joined:
        sample_log("failed to join, exit")
        sys.exit(-1)

    sample_log("client joined")
    while True:
        try:
            resp_type, extras = client.wait_next()
            cyc = extras.get("cycle", "N/A")
            sample_log(f"wait_next done: {resp_type.value}, cycle={cyc}, count={proc_count}")
            if resp_type == ResponseType.START:
                sample_log(f"got START, do some process with {args.proc_time_sec:.3f} sec ...")
                # some process here.
                time.sleep(args.proc_time_sec)
                # client must send DONE and send READY (wait_next).
                client.notify_done()
            elif resp_type == ResponseType.SKIP:
                # client must send READY (wait_next) for next proc.
                sample_log("got SKIP, retry")
            elif resp_type == ResponseType.LATE:
                # client must send READY (wait_next) for next proc.
                sample_log("got LATE, retry")
            else:
                # client must send EXIT if got ERROR.
                sample_log(
                    f"got {resp_type.value}, going to exit (reason={extras.get('reason', 'N/A')}, cid={extras.get('cid', 'N/A')})")
                break

            # logic for a sample program.
            proc_count += 1
            if proc_count >= PROC_COUNT_MAX:
                sample_log("completed, going to exit")
                break
        except KeyboardInterrupt:
            sample_log("abort, going to exit")
            break
    client.exit()
