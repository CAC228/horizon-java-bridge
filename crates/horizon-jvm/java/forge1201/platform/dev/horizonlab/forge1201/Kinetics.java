package dev.horizonlab.forge1201;

import com.google.gson.Gson;
import com.google.gson.JsonParser;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.HashMap;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.ResourceLocation;
import net.minecraft.world.level.block.EntityBlock;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.Property;
import net.minecraftforge.registries.ForgeRegistries;

/**
 * One batch of real Create block entities. All calls are on the Horizon simulation
 * thread. Horizon supplies wheel currents and the horizontal belt topology.
 * Resolve Create only when asked, so packs without it have no linkage dependency.
 */
public final class Kinetics {
    private final BlockEntity[] parts;
    private final Method setSpeed;
    private final Method getSpeed;
    private final String layout;
    private final String[] names;
    private final String[] facing;
    private final String[] segments;

    private record Pos(int x, int y, int z) {}

    @SuppressWarnings({"rawtypes", "unchecked"})
    private static BlockState with(BlockState state, String key, String value) {
        for (Property prop : state.m_61147_()) {
            if (key.equals(prop.m_61708_())) {
                return state.m_61124_(prop, (Comparable) prop.m_6215_(value).orElseThrow());
            }
        }
        throw new IllegalArgumentException("No property " + key + " on " + state);
    }

    // Rust admits only complete horizontal runs. Adjacent runs must not leak
    // rotation into each other through their ends or through parallel middles.
    private boolean beltLink(int from, int to, int dx, int dy, int dz) {
        if (dy != 0 || !facing[from].equals(facing[to])) return false;
        int step = switch (facing[from]) {
            case "east" -> dz == 0 ? dx : 0;
            case "west" -> dz == 0 ? -dx : 0;
            case "north" -> dx == 0 ? -dz : 0;
            case "south" -> dx == 0 ? dz : 0;
            default -> 0;
        };
        return step == 1 && !"end".equals(segments[from]) && !"start".equals(segments[to]);
    }

    public static Kinetics build(String input) throws Exception {
        var thread = Thread.currentThread();
        var previous = thread.getContextClassLoader();
        try {
            thread.setContextClassLoader(Kinetics.class.getClassLoader());
            return new Kinetics(input);
        } finally {
            thread.setContextClassLoader(previous);
        }
    }

    private Kinetics(String input) throws Exception {
        String prefix = "com.simibubi.create.content.kinetics.";
        Class<?> kinetic = Class.forName(prefix + "base.KineticBlockEntity");
        Class<?> propagator = Class.forName(prefix + "RotationPropagator");
        Method ratio = propagator.getDeclaredMethod("getRotationSpeedModifier", kinetic, kinetic);
        if (!ratio.trySetAccessible()) throw new IllegalStateException("Create rotation API unavailable");
        Method generated = kinetic.getMethod("getGeneratedSpeed");
        setSpeed = kinetic.getMethod("setSpeed", float.class);
        getSpeed = kinetic.getMethod("getSpeed");

        var rows = JsonParser.parseString(input).getAsJsonArray();
        parts = new BlockEntity[rows.size()];
        BlockEntity[] contacts = new BlockEntity[parts.length];
        names = new String[parts.length];
        facing = new String[parts.length];
        segments = new String[parts.length];
        var index = new HashMap<Pos, Integer>();
        float[] sources = new float[parts.length];
        for (int i = 0; i < parts.length; i++) {
            var row = rows.get(i).getAsJsonArray();
            var xyz = row.get(0).getAsJsonArray();
            var p = new Pos(xyz.get(0).getAsInt(), xyz.get(1).getAsInt(), xyz.get(2).getAsInt());
            if (index.put(p, i) != null) throw new IllegalArgumentException("Duplicate kinetic block " + p);
            String name = names[i] = row.get(1).getAsString();
            String axis = facing[i] = row.get(2).getAsString();
            segments[i] = row.get(3).getAsString();
            var block = ForgeRegistries.BLOCKS.getValue(ResourceLocation.fromNamespaceAndPath("create", name));
            var state = block.m_49966_(); // defaultBlockState
            state = switch (name) {
                case "creative_motor", "water_wheel", "mechanical_press" -> with(state, "facing", axis);
                case "shaft", "cogwheel", "large_cogwheel", "large_water_wheel" -> with(state, "axis", axis);
                case "belt" -> with(with(state, "facing", axis), "part", segments[i]);
                default -> throw new IllegalArgumentException("Unsupported Create block " + name);
            };
            var pos = new BlockPos(p.x, p.y, p.z);
            parts[i] = ((EntityBlock) block).m_142194_(pos, state); // newBlockEntity
            // BeltBlock queries a controller through a Level. Use the actual
            // perpendicular Create shaft at each pulley for external contacts.
            if (!name.equals("belt")) {
                contacts[i] = parts[i];
            } else if (!segments[i].equals("middle")) {
                var shaft = ForgeRegistries.BLOCKS.getValue(ResourceLocation.fromNamespaceAndPath("create", "shaft"));
                boolean alongX = "east".equals(axis) || "west".equals(axis);
                var pulley = with(shaft.m_49966_(), "axis", alongX ? "z" : "x");
                contacts[i] = ((EntityBlock) shaft).m_142194_(pos, pulley);
            }
            if (!kinetic.isInstance(parts[i])) throw new IllegalStateException("No kinetic entity for " + state);
            boolean wheel = name.equals("water_wheel") || name.equals("large_water_wheel");
            if (wheel) parts[i].getClass().getField("flowScore").setInt(parts[i], row.get(4).getAsInt());
            if (wheel || name.equals("creative_motor")) sources[i] = (float) generated.invoke(parts[i]);
        }

        // Face contacts (shafts, small gears) and edge contacts (large gears).
        // Use the installed mod to decide whether they mesh and at what ratio.
        var links = new ArrayList<Object[]>();
        for (var entry : index.entrySet()) {
            var p = entry.getKey();
            int from = entry.getValue();
            for (int dx = -1; dx <= 1; dx++)
                for (int dy = -1; dy <= 1; dy++)
                    for (int dz = -1; dz <= 1; dz++) {
                        int distance = Math.abs(dx) + Math.abs(dy) + Math.abs(dz);
                        if (distance == 0 || distance > 2) continue;
                        var to = index.get(new Pos(p.x + dx, p.y + dy, p.z + dz));
                        if (to == null) continue;
                        if ("belt".equals(names[from]) && "belt".equals(names[to])) {
                            if (beltLink(from, to, dx, dy, dz)) links.add(new Object[]{from, to, 1f});
                            continue;
                        }
                        if (contacts[from] == null || contacts[to] == null) continue;
                        float factor = (float) ratio.invoke(null, contacts[from], contacts[to]);
                        if (factor != 0) links.add(new Object[]{from, to, factor});
                    }
        }
        int cycle = 0;
        if (java.util.Arrays.asList(names).contains("mechanical_press")) {
            cycle = Class.forName(prefix + "press.PressingBehaviour").getField("CYCLE").getInt(null);
            if (cycle <= 0) throw new IllegalStateException("Invalid Create press cycle");
        }
        layout = new Gson().toJson(new Object[]{sources, links, cycle});
    }

    public String layout() { return layout; }

    /** The component solver lives in Rust. Read the resulting speed back from Create. */
    public float[] apply(float[] rpm) throws Exception {
        if (rpm.length != parts.length) throw new IllegalArgumentException("Kinetic array length");
        for (int i = 0; i < parts.length; i++) setSpeed.invoke(parts[i], rpm[i]);
        // Read actual speeds, then one per-part processing rate. A belt rate
        // is signed distance along facing. A press rate advances its cycle.
        float[] result = java.util.Arrays.copyOf(speeds(), parts.length * 2);
        for (int i = 0; i < parts.length; i++) {
            if (result[i] == 0) continue;
            var part = parts[i];
            if (names[i].equals("belt")) {
                result[i + parts.length] = (float) part.getClass()
                        .getMethod("getDirectionAwareBeltMovementSpeed").invoke(part);
            } else if (names[i].equals("mechanical_press")) {
                var press = part.getClass().getMethod("getPressingBehaviour").invoke(part);
                result[i + parts.length] = (int) press.getClass().getMethod("getRunningTickSpeed").invoke(press);
            }
        }
        return result;
    }

    public float[] speeds() throws Exception {
        float[] rpm = new float[parts.length];
        for (int i = 0; i < rpm.length; i++) rpm[i] = (float) getSpeed.invoke(parts[i]);
        return rpm;
    }
}
