"""Sample macOS process CPU, physical footprint and disk counters for one payroll commit."""
import ctypes as ct
import errno
import json
import os
import select
import sys


class Usage(ct.Structure):
    # rusage_info_v2 from the macOS SDK's sys/resource.h.
    _fields_ = [("uuid", ct.c_ubyte * 16)] + [(name, ct.c_uint64) for name in (
        "user", "system", "pkg_wakeups", "interrupt_wakeups", "pageins", "wired", "resident",
        "footprint", "started", "exited", "child_user", "child_system", "child_wakeups",
        "child_interrupts", "child_pageins", "child_elapsed", "read_bytes", "write_bytes")]


class Timebase(ct.Structure):
    _fields_ = [("numerator", ct.c_uint32), ("denominator", ct.c_uint32)]


def monitor(app_pid, postmaster):
    if sys.platform != "darwin":
        raise RuntimeError("The optional physical-footprint sampler requires macOS.")
    lib = ct.CDLL("/usr/lib/libproc.dylib", use_errno=True)
    lib.proc_pid_rusage.argtypes = [ct.c_int, ct.c_int, ct.POINTER(Usage)]
    lib.proc_listchildpids.argtypes = [ct.c_int, ct.c_void_p, ct.c_int]
    base = Timebase()
    if ct.CDLL("/usr/lib/libSystem.B.dylib").mach_timebase_info(ct.byref(base)) or not base.denominator:
        raise RuntimeError("Cannot determine the CPU time unit")
    seconds_per_tick = base.numerator / base.denominator / 1e9

    def database_pids():
        size = 64
        while True:
            children = (ct.c_int * size)()
            count = lib.proc_listchildpids(postmaster, children, ct.sizeof(children))
            if count <= 0:
                raise RuntimeError("Cannot enumerate PostgreSQL workers")
            if count < size:
                return [postmaster, *children[:count]]
            size *= 2

    previous = {}
    result = {name: {"cpu_seconds": 0, "peak_footprint_bytes": 0, "disk_read_bytes": 0,
                     "disk_written_bytes": 0} for name in ("app", "postgres")}
    combined_peak = samples = 0

    def sample():
        nonlocal combined_peak, samples
        total = 0
        for group, pids in (("app", [app_pid]), ("postgres", database_pids())):
            memory = 0
            for pid in pids:
                u = Usage()
                if lib.proc_pid_rusage(pid, 2, ct.byref(u)):
                    err = ct.get_errno()
                    if err == errno.ESRCH and pid not in (app_pid, postmaster):
                        continue
                    raise OSError(err, os.strerror(err))
                key = (pid, u.started)
                counters = (u.user + u.system, u.read_bytes, u.write_bytes)
                old = previous.get(key, counters if samples == 0 else (0, 0, 0))
                result[group]["cpu_seconds"] += (counters[0] - old[0]) * seconds_per_tick
                result[group]["disk_read_bytes"] += counters[1] - old[1]
                result[group]["disk_written_bytes"] += counters[2] - old[2]
                previous[key] = counters
                memory += u.footprint
            if samples == 0:
                result[group]["starting_footprint_bytes"] = memory
            result[group]["peak_footprint_bytes"] = max(result[group]["peak_footprint_bytes"], memory)
            total += memory
        combined_peak = max(combined_peak, total)
        samples += 1

    sample()
    print("ready", flush=True)
    while not select.select([sys.stdin], [], [], 0.025)[0]:
        sample()
    sample()
    print(json.dumps({**result, "peak_combined_footprint_bytes": combined_peak, "observations": samples}))


if __name__ == "__main__":
    monitor(int(sys.argv[1]), int(sys.argv[2]))
