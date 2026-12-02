package dev.krasnokamen.harness;

import java.io.IOException;
import java.lang.instrument.Instrumentation;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import net.fabricmc.api.EnvType;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.ModContainer;
import net.fabricmc.loader.api.metadata.ModOrigin;
import net.fabricmc.loader.impl.FabricLoaderImpl;
import net.fabricmc.loader.impl.launch.knot.Knot;

/** A JVM agent/launcher, never a Fabric mod. Bind MCP to Knot's Minecraft classes. */
public final class PureTargetFabric {
    private static final String PREFIX = "krasnokamen.pureTarget.";
    private static final String AGENT = "dev.krasnokamen.agent.javaagent.KrasnokamenClientAgent";
    // The delegate cannot retransform classes. Detect a preLaunch entrypoint loading its hook targets early.
    private static final Set<String> WATCHED = Set.of(
        "net.minecraft.client.Minecraft", "net.minecraft.client.gui.Gui",
        "net.minecraft.client.multiplayer.ClientPacketListener",
        "net.minecraft.network.PacketProcessor$ListenerAndPacket"
    );
    private static Instrumentation instrumentation;

    private PureTargetFabric() {}

    public static void premain(String args, Instrumentation inst) {
        instrumentation = inst;
    }

    public static void main(String[] args) throws Exception {
        Objects.requireNonNull(instrumentation, "Launch PureTargetFabric with its -javaagent");
        if (Runtime.version().feature() != 25) throw new IllegalStateException("Pure-target requires Java 25");
        Knot knot = new Knot(EnvType.CLIENT);
        ClassLoader target = knot.init(args);
        attest(FabricLoader.getInstance(), target);
        for (Class<?> clazz : instrumentation.getAllLoadedClasses()) {
            if (WATCHED.contains(clazz.getName())) {
                throw new IllegalStateException("Minecraft class loaded before MCP instrumentation: " + clazz);
            }
        }
        // Do NOT expose this jar to the system class loader, which would resolve a second Minecraft.
        Path agentJar = path("agentJar");
        knot.addToClassPath(agentJar);
        Class<?> agent = knot.loadIntoTarget(AGENT);
        if (agent.getClassLoader() != target ||
                !Path.of(agent.getProtectionDomain().getCodeSource().getLocation().toURI()).equals(agentJar)) {
            throw new IllegalStateException("MCP agent did not originate from the pinned jar inside Knot");
        }
        agent.getMethod("premain", String.class, Instrumentation.class).invoke(null, null, instrumentation);
        FabricLoaderImpl.INSTANCE.getGameProvider().launch(target);
    }

    private static Path path(String key) throws IOException {
        return Path.of(Objects.requireNonNull(System.getProperty(PREFIX + key), PREFIX + key)).toRealPath();
    }

    private static void attest(FabricLoader fabric, ClassLoader target) throws IOException {
        String modId = System.getProperty(PREFIX + "modId");
        Map<String, Path> roots = Map.of(
            modId, path("modJar"), "fabric-api", path("apiJar"), "fabricloader", path("loaderJar"),
            "minecraft", path("clientJar"), "java", Path.of(System.getProperty("java.home")).toRealPath()
        );
        for (var expected : Map.of(modId, "modVersion", "fabric-api", "apiVersion",
                "fabricloader", "loaderVersion", "minecraft", "minecraftVersion").entrySet()) {
            ModContainer mod = fabric.getModContainer(expected.getKey()).orElseThrow(
                () -> new IllegalStateException("Missing Fabric mod " + expected.getKey()));
            var origin = mod.getOrigin();
            if (origin.getKind() != ModOrigin.Kind.PATH ||
                    !origin.getPaths().equals(List.of(roots.get(expected.getKey()))) ||
                    !mod.getMetadata().getVersion().getFriendlyString().equals(
                        System.getProperty(PREFIX + expected.getValue()))) {
                throw new IllegalStateException("Unexpected Fabric mod version or source: " + mod);
            }
        }
        if (fabric.isModLoaded("krasnokamen_loader") ||
                target.getResource("dev/krasnokamen/loader/fabric/KrasnokamenFabricLoader.class") != null) {
            throw new IllegalStateException("Krasnokamen Loader is present in a pure-target runtime");
        }
        List<String> rows = new ArrayList<>();
        rows.add("mod_id\tversion\torigin");
        for (ModContainer mod : fabric.getAllMods().stream()
                .sorted(Comparator.comparing(m -> m.getMetadata().getId())).toList()) {
            String id = mod.getMetadata().getId();
            ModOrigin origin = mod.getOrigin();
            ModContainer root = mod;
            while (root.getOrigin().getKind() == ModOrigin.Kind.NESTED) {
                String parent = root.getOrigin().getParentModId();
                root = fabric.getModContainer(parent).orElseThrow();
            }
            var expected = roots.get(root.getMetadata().getId());
            if (expected == null || root.getOrigin().getKind() != ModOrigin.Kind.PATH ||
                    !root.getOrigin().getPaths().equals(List.of(expected))) {
                throw new IllegalStateException("Unpinned Fabric mod origin: " + mod);
            }
            String source = origin.getKind() == ModOrigin.Kind.NESTED
                ? origin.getParentModId() + ":" + origin.getParentSubLocation()
                : expected.toString();
            rows.add(id + "\t" + mod.getMetadata().getVersion().getFriendlyString() + "\t" + source);
        }
        Path receipt = fabric.getGameDir().resolve("pure-target-loaded-mods.tsv");
        Files.write(receipt, rows);
        System.out.println("Pure-target Fabric origins verified; Krasnokamen Loader absent: " + receipt);
    }
}
