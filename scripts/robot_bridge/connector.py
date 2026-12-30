"""Profile negotiation on observation receipt. No parsing on the command path."""
import re

PARTS = frozenset(("base", "lift", "left", "right"))
IDENTIFIER = re.compile(r"[A-Za-z0-9_-]{1,96}")


def compile_profile(profile, expected):
    if (not isinstance(profile, dict) or set(profile) != {"version", "device", "boot", "revision", "parts"}
            or type(profile["version"]) is not int or profile["version"] != 1):
        raise ValueError("Unsupported connector profile")
    for key in ("device", "boot", "revision"):
        if not isinstance(profile[key], str) or not IDENTIFIER.fullmatch(profile[key]):
            raise ValueError("Invalid connector identity")
    if profile["device"] != expected:
        raise ValueError("Robot identity mismatch")
    parts = profile["parts"]
    if (not isinstance(parts, list) or len(parts) > len(PARTS)
            or not all(isinstance(p, str) and p in PARTS for p in parts)
            or len(set(parts)) != len(parts)):
        raise ValueError("Invalid connector parts")
    return frozenset(parts)


def negotiate(session, telemetry):
    caps = telemetry.get("capabilities", {})
    if not isinstance(caps, dict):
        raise ValueError("Invalid capabilities")
    if "profile" not in session and session.get("expected_profile") is not None:
        if caps.get("connector") != session["expected_profile"]:
            raise ValueError("Restore requires the original robot profile")
    if "connector" not in caps and "profile" not in session:
        session["legacy"] = True
        return  # Existing protocol-3 host.
    if session.get("legacy"):
        raise ValueError("Profile appeared on a legacy link. Verify the device again.")
    profile = caps.get("connector")
    if "profile" not in session:
        session["parts"] = compile_profile(profile, session.get("device_id"))
        session["profile"] = profile
        session["binding"] = ":".join(profile[key] for key in ("device", "boot", "revision"))
    elif (profile != session["profile"] or type(profile["version"]) is not int):
        raise ValueError("Robot profile changed. Disconnect and verify the robot again.")
    parts = session["parts"]
    control = telemetry.get("control")
    if not isinstance(control, dict):
        raise ValueError("Invalid connector control state")
    if "studio_parts" in control:
        grants = control["studio_parts"]
        if not isinstance(grants, list) or len(grants) > 4 or not all(isinstance(p, str) and p in parts for p in grants):
            raise ValueError("Invalid Studio access")
        parts = parts.intersection(grants)
    # Descriptions can only remove existing driver operations. Live health and
    # per-part ownership remain authoritative, including on every renewal.
    for field, part in (("base_ready", "base"), ("lift_ready", "lift")):
        caps[field] = part in parts and caps.get(field) is True
    arms = caps.get("arms", {})
    if not isinstance(arms, dict):
        raise ValueError("Invalid arm readings")
    caps["arms"] = {side: arm for side, arm in arms.items()
                    if side in ("left", "right") and side in parts
                    and isinstance(arm, dict) and arm.get("ready") is True}
    if not parts or caps.get("stop_motion") is not True or caps.get("command_expiry") is not True:
        caps["command_expiry"] = False
