import com.google.gson.stream.JsonWriter;
import java.io.FileWriter;
import java.util.TreeMap;
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.SoundType;
import net.minecraft.world.level.block.state.BlockState;

public final class BlockSoundExtractor {
    public static void main(String[] args) throws Exception {
        if (args.length != 1) throw new IllegalArgumentException("expected output JSON path");
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        if (!SharedConstants.getCurrentVersion().name().equals("26.3")) {
            throw new IllegalStateException("expected vanilla 26.3");
        }
        TreeMap<String, SoundType> sounds = new TreeMap<>();
        int states = 0;
        for (Block block : BuiltInRegistries.BLOCK) {
            SoundType sound = block.defaultBlockState().getSoundType();
            for (BlockState state : block.getStateDefinition().getPossibleStates()) {
                SoundType actual = state.getSoundType();
                if (!actual.getStepSound().equals(sound.getStepSound())
                        || actual.getVolume() != sound.getVolume()
                        || actual.getPitch() != sound.getPitch()) {
                    throw new IllegalStateException("state-dependent step sound: " + state);
                }
                states++;
            }
            sounds.put(BuiltInRegistries.BLOCK.getKey(block).toString(), sound);
        }
        try (FileWriter file = new FileWriter(args[0]); JsonWriter out = new JsonWriter(file)) {
            out.setIndent("  ");
            out.beginObject();
            for (var entry : sounds.entrySet()) {
                SoundType sound = entry.getValue();
                out.name(entry.getKey()).beginArray();
                out.value(sound.getStepSound().location().toString());
                out.value(sound.getVolume());
                out.value(sound.getPitch());
                out.endArray();
            }
            out.endObject();
            out.flush();
            file.write('\n');
        }
        System.err.println("vanilla 26.3 block step sounds: " + sounds.size() + " blocks, " + states + " states; no per-state differences");
    }
}
