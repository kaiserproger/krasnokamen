#!/usr/bin/env bash
# Why does `@e` see nothing on the probe server? Minimal check.
set -u
d=/tmp/summonnbt-vanilla2
rm -rf "$d"; mkdir -p "$d"; cd "$d"
cp /run/media/kaiserroman/games/solaris-work/tools-cache/minecraft/26.3/server.jar "$d/server.jar"
echo eula=true > "$d/eula.txt"
printf 'online-mode=false\nlevel-type=minecraft:flat\nspawn-protection=0\nmax-tick-time=-1\npause-when-empty-seconds=0\n' > "$d/server.properties"
JAVA=/run/media/kaiserroman/games/solaris-work/tools-cache/jdk/temurin-25/bin/java
mkfifo "$d/in"
"$JAVA" -Xms256M -Xmx1280M -jar "$d/server.jar" nogui < "$d/in" > "$d/server.log" 2>&1 &
pid=$!
exec 3> "$d/in"
for _ in $(seq 1 180); do grep -q 'Done (' "$d/server.log" && break; sleep 1; done
send() { echo "$1" >&3; sleep 1; }
send 'forceload add 0 0'
send 'summon minecraft:chicken 0 100 0 {NoAI:1b,Invulnerable:1b,Tags:["t1"]}'
send 'execute if entity @e[type=minecraft:chicken] run say ChickensPresent'
send 'data get entity @e[type=minecraft:chicken,limit=1] Pos'
send 'data get entity @e[tag=t1,limit=1]'
send 'data get entity @e[type=minecraft:chicken,limit=1] IsBaby'
send 'time query gametime'
send 'forceload query'
send 'stop'
exec 3>&-
wait "$pid"
echo "=== lines ==="
grep -nE 'System chat|entity data|Present|Serialization|forceload|Chunk' "$d/server.log" | tail -40
