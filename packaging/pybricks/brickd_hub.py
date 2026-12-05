# brickd — programme générique pour un hub LEGO sous Pybricks.
#
# À téléverser une fois sur le hub (bouton « Download » de code.pybricks.com,
# ou `pybricksdev download ble brickd_hub.py`). brickd le démarre ensuite à
# chaque connexion et lui envoie les consignes, une par ligne :
#   "A P 50"  puissance de 50 % sur le port A (moteurs)
#   "A S -30" servo : angle de -30° (moteurs à encodeur)
#   "A L 80"  lumière à 80 %
#   "X"       tout arrêter
# Sans consigne pendant une seconde, tout s'arrête (sécurité).

from pybricks.hubs import ThisHub
from pybricks.parameters import Port
from pybricks.pupdevices import DCMotor, Light, Motor
from pybricks.tools import StopWatch, wait
from uselect import poll
from usys import stdin, stdout

hub = ThisHub()
devices = {}
for name in "ABCDEF":
    port = getattr(Port, name, None)
    if port is None:
        continue
    for cls in (Motor, DCMotor, Light):
        try:
            devices[name] = cls(port)
            break
        except Exception:
            pass


def stop_all():
    for d in devices.values():
        try:
            if isinstance(d, Light):
                d.off()
            else:
                d.stop()
        except Exception:
            pass


def handle(line):
    parts = line.split()
    if not parts:
        return
    if parts[0] == "X":
        stop_all()
        return
    if len(parts) != 3 or parts[0] not in devices:
        return
    d = devices[parts[0]]
    cmd = parts[1]
    try:
        value = int(parts[2])
    except ValueError:
        return
    try:
        if cmd == "P" and not isinstance(d, Light):
            if value == 0:
                d.stop()
            else:
                d.dc(value)
        elif cmd == "S" and isinstance(d, Motor):
            d.track_target(value)
        elif cmd == "L" and isinstance(d, Light):
            if value <= 0:
                d.off()
            else:
                d.on(value)
    except Exception:
        pass


p = poll()
p.register(stdin)
line = ""
since_command = StopWatch()
since_report = StopWatch()
stdout.write("ready " + " ".join(n + ":" + type(d).__name__ for n, d in devices.items()) + "\n")
while True:
    while p.poll(0):
        c = stdin.read(1)
        if c == "\n":
            handle(line)
            line = ""
            since_command.reset()
        elif len(line) < 32:
            line += c
    if since_command.time() > 1000:
        stop_all()
        since_command.reset()
    if since_report.time() > 5000:
        stdout.write("batt %d\n" % hub.battery.voltage())
        since_report.reset()
    wait(5)
