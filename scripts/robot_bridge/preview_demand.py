"""Optional, expiring LAN preview demand. Never uses the action socket."""

import zmq


CAMERAS = ("front_left", "front_bottom", "front_right", "wrist_left", "wrist_right")


class PreviewDemand:
    def __init__(self, context):
        self.context = context
        self.socket = None
        self.identity = None
        self.demand = {}
        self.next_send = 0
        self.blocked_until = 0

    def close(self):
        if self.socket is not None:
            self.socket.close(linger=0)
            self.socket = None
        self.identity = None
        self.demand.clear()

    def note(self, camera, fps, now):
        if camera in CAMERAS and type(fps) is int and 1 <= fps <= 15:
            self.demand[camera] = (fps, now + 1.5)

    def suspend(self, now):
        # Photos, tracking and recording need the normal observation stream.
        self.close()
        self.blocked_until = now + 2.5

    def service(self, session, now):
        if not self.demand or now < self.blocked_until:
            return
        telemetry = session.get("observation", {}).get("telemetry", {})
        # The Universal Robot Connector validates device, boot and revision
        # before publishing observations. Never trust a bare host flag.
        identity = session.get("binding")
        if (not identity or session.get("profile_fault")
                or telemetry.get("capabilities", {}).get("preview_v1") is not True
                or (session["command_port"], session["observation_port"]) != (5555, 5556)
                or session["needs_sample"] or not session["observation_ready"]
                or (self.identity is not None and identity != self.identity)):
            self.close()
            return
        if now < self.next_send:
            return
        try:
            if self.socket is None:
                self.identity = identity
                self.socket = self.context.socket(zmq.PUSH)
                self.socket.setsockopt(zmq.IMMEDIATE, 1)
                self.socket.setsockopt(zmq.SNDHWM, 1)
                self.socket.connect(f"tcp://{session['ip']}:5558")
                self.next_send = now + .05
                return
            # A paused workspace requests only the full-resolution baseline.
            # The host automatically returns to normal when renewals stop.
            values = ",".join(f"{name}:{rate}" for name, (rate, until) in self.demand.items() if now < until)
            self.socket.send(f"{identity} preview {values or '-'}".encode("ascii"), zmq.NOBLOCK)
            self.next_send = now + 1
        except zmq.ZMQError:
            # Unreachable or busy preview channels must never hold up observations.
            self.suspend(now)
