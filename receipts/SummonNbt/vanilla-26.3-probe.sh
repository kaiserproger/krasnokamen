#!/usr/bin/env bash
# Vanilla 26.3 summon probe for SUMMON-REJECTS-UNUSED-ENTITY-NBT.
# Establishes, from the local bundler jar, what vanilla does with an NBT key the
# target entity does not read (ignore) versus a wrong type for a key it does read.
set -u
d=/tmp/summonnbt-vanilla
rm -rf "$d"; mkdir -p "$d"; cd "$d"
cp /run/media/kaiserroman/games/solaris-work/tools-cache/minecraft/26.3/server.jar "$d/server.jar"
echo eula=true > "$d/eula.txt"
printf 'online-mode=false\nlevel-type=minecraft:flat\nspawn-protection=0\nmax-tick-time=-1\npause-when-empty-seconds=0\n' > "$d/server.properties"
JAVA=/run/media/kaiserroman/games/solaris-work/tools-cache/jdk/temurin-25/bin/java
mkfifo "$d/in"
"$JAVA" -Xms256M -Xmx1280M -jar "$d/server.jar" nogui < "$d/in" > "$d/server.log" 2>&1 &
pid=$!
exec 3> "$d/in"
for _ in $(seq 1 180); do
    grep -q 'Done (' "$d/server.log" && break
    sleep 1
done
send() { echo "$1" >&3; sleep 1; }
# Keep the chunk with the probe entities loaded on an empty server.
send 'forceload add 0 0'
# Row command: unused key for the target entity.
send 'summon minecraft:chicken 0 100 0 {IsBaby:1b,NoAI:1b,Invulnerable:1b,Rotation:[0f,0f],Tags:["t1"]}'
# A real vanilla save field of another species (Pig's `Saddle`): unused by a chicken.
send 'summon minecraft:chicken 0 100 2 {NoAI:1b,Invulnerable:1b,Saddle:1b,Tags:["t2"]}'
# A key no vanilla entity reads.
send 'summon minecraft:chicken 0 100 4 {NoAI:1b,Invulnerable:1b,FooBarBaz:1b,Tags:["t3"]}'
# Unused key carrying a type the owning entity would reject.
send 'summon minecraft:chicken 0 100 6 {NoAI:1b,Invulnerable:1b,IsBaby:"abc",Tags:["t4"]}'
# Wrong type for a key the chicken does read (`Health` is the living entity's own field).
send 'summon minecraft:chicken 0 100 8 {NoAI:1b,Invulnerable:1b,Health:"abc",Tags:["t5"]}'
# Used key: the chicken is AgeableMob, so `Age` applies.
send 'summon minecraft:chicken 0 100 10 {NoAI:1b,Invulnerable:1b,Age:-24000,Tags:["t6"]}'
# The same `IsBaby` key does apply to the family that reads it (the zombie).
send 'summon minecraft:zombie 0 100 20 {NoAI:1b,Invulnerable:1b,IsBaby:1b,Tags:["z1"]}'
for t in t1 t2 t3 t4 t5 t6; do
    send "execute if entity @e[tag=$t] run say ${t}Present"
done
send 'data get entity @e[tag=z1,limit=1] IsBaby'
send 'data get entity @e[tag=t1,limit=1]'
send 'data get entity @e[tag=t1,limit=1] IsBaby'
send 'data get entity @e[tag=t2,limit=1] Saddle'
send 'data get entity @e[tag=t3,limit=1] FooBarBaz'
send 'data get entity @e[tag=t5,limit=1] Health'
send 'data get entity @e[tag=t6,limit=1] Age'
send 'stop'
exec 3>&-
wait "$pid"
echo "=== probe lines ==="
grep -nE 'Summoned|Present|entity data|No entity|No such|Unknown|does not|Invalid|Expected|Incorrect|Serialization|error|Error|Found no' "$d/server.log" | tail -50
