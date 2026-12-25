package dev.horizonlab.forge1201;

import com.google.gson.Gson;
import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.stream.JsonWriter;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.Locale;
import java.util.Optional;
import java.util.Set;
import java.util.StringJoiner;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.function.Function;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.ResourceLocation;
import net.minecraft.server.packs.PackResources;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.PathPackResources;
import net.minecraft.server.packs.repository.ServerPacksSource;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.tags.TagLoader;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.RenderShape;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.Property;
import net.minecraft.world.phys.shapes.VoxelShape;
import net.minecraftforge.fml.ModList;
import net.minecraftforge.registries.ForgeRegistries;

/**
 * Export the live SRG 1.20.1 registry in the format of horizon-port-pack's oracle::Facts.
 * Vanilla blocks are the template candidates. Evaluate static shapes with an empty level,
 * before a server or player exists. This cannot sample drops or dynamic world behavior.
 */
public final class Content {
    private static final Gson JSON = new Gson();
    private static final EmptyBlockGetter EMPTY = EmptyBlockGetter.INSTANCE;
    private static final BlockPos ZERO = BlockPos.f_121853_;

    private Content() {}

    public static String exportFacts(String output) throws IOException {
        // A thread attached via JNI initially sees the system class path. Forge's
        // event transformers look up parent classes through its context loader.
        var thread = Thread.currentThread();
        var previous = thread.getContextClassLoader();
        try {
            thread.setContextClassLoader(Content.class.getClassLoader());
            return writeFacts(output);
        } finally {
            thread.setContextClassLoader(previous);
        }
    }

    // Mod registration order can differ between JVMs. Sort the export only,
    // leaving Forge's IDs and registration order intact.
    private static <T> Iterable<T> ordered(Iterable<T> values, Function<T, ResourceLocation> key) {
        var sorted = new ArrayList<T>();
        values.forEach(sorted::add);
        sorted.sort(Comparator.comparing(key));
        return sorted;
    }

    private static String writeFacts(String output) throws IOException {
        Set<String> reduced = projectedBlocks();
        var namespaces = new TreeSet<String>();
        Path path = Path.of(output);
        Files.createDirectories(path.getParent());
        try (var json = new JsonWriter(Files.newBufferedWriter(path))) {
            json.beginObject().name("minecraft").value("1.20.1");
            json.name("tools").beginArray().endArray(); // No world for loot sampling yet.
            json.name("blocks").beginObject();
            for (var block : ordered(ForgeRegistries.BLOCKS, ForgeRegistries.BLOCKS::getKey)) {
                var key = ForgeRegistries.BLOCKS.getKey(block);
                if (key.m_135827_().equals("forge")) continue;
                namespaces.add(key.m_135827_());
                try {
                    json.name(key.toString());
                    JSON.toJson(blockFacts(block, reduced.contains(key.toString())), json);
                } catch (RuntimeException e) {
                    throw new IllegalStateException("Cannot export Forge block " + key, e);
                }
            }
            json.endObject().name("items").beginObject();
            namespaces.remove("minecraft");
            for (var item : ordered(ForgeRegistries.ITEMS, ForgeRegistries.ITEMS::getKey)) {
                var id = ForgeRegistries.ITEMS.getKey(item);
                if (id.m_135827_().equals("minecraft") || id.m_135827_().equals("forge")) continue;
                namespaces.add(id.m_135827_());
                var stack = new ItemStack(item);
                json.name(id.toString()).beginObject();
                json.name("class").value(item.getClass().getName());
                json.name("max_stack_size").value(stack.m_41741_());
                json.name("rarity").value(stack.m_41791_().name().toLowerCase(Locale.ROOT));
                if (item instanceof BlockItem bi) {
                    json.name("block").value(ForgeRegistries.BLOCKS.getKey(bi.m_40614_()).toString());
                }
                json.endObject();
            }
            json.endObject().name("tags").beginObject().name("item");
            JSON.toJson(JSON.toJsonTree(itemTags()), json);
            json.endObject().endObject();
        }
        return String.join(",", namespaces);
    }

    // Load the installed jars' static item tags in the game's own format, including
    // nested references and optional entries. No player data packs or server reload.
    private static TreeMap<String, TreeSet<String>> itemTags() throws IOException {
        var packs = new ArrayList<PackResources>();
        packs.add(ServerPacksSource.m_246173_()); // createVanillaPackSource
        for (var mod : ModList.get().getModFiles()) {
            var file = mod.getFile();
            if (mod.getMods().stream().anyMatch(m -> m.getModId().equals("minecraft"))) continue;
            if (Files.isDirectory(file.findResource("data"))) {
                packs.add(new PathPackResources(file.getFileName(), file.findResource(""), false));
            }
        }
        var result = new TreeMap<String, TreeSet<String>>();
        try (var resources = new MultiPackResourceManager(PackType.SERVER_DATA, packs)) {
            var loader = new TagLoader<ResourceLocation>(key -> ForgeRegistries.ITEMS.containsKey(key)
                    ? Optional.of(key) : Optional.empty(), "tags/items");
            for (var entry : loader.m_203900_(resources).entrySet()) {
                var ids = new TreeSet<String>();
                for (var id : entry.getValue()) ids.add(id.toString());
                result.put(entry.getKey().toString(), ids);
            }
            if (ModList.get().isLoaded("create")) Pressing.load(resources, result);
            if (ModList.get().isLoaded("farmersdelight")) Cooking.load(resources, result);
        }
        return result;
    }

    private static Set<String> projectedBlocks() {
        String env = System.getenv("HORIZON_FORGE1201_STATE_BUDGET");
        if (env == null || env.isBlank()) return Set.of();
        int limit = Integer.parseInt(env);
        var plan = new StateBudget();
        var exact = Set.of("minecraft", "create", "farmersdelight", "ironchest");
        for (Block block : ForgeRegistries.BLOCKS) {
            var id = ForgeRegistries.BLOCKS.getKey(block);
            String ns = id.m_135827_();
            if (ns.equals("forge")) continue;
            int n = block.m_49965_().m_61056_().size();
            int keep = 1;
            for (var p : block.m_49965_().m_61092_()) {
                if (orientation(p)) keep *= p.m_6908_().size();
            }
            plan.add(id.toString(), n, exact.contains(ns) ? n : keep);
        }
        return plan.select(limit);
    }

    private static boolean orientation(Property<?> property) {
        return switch (property.m_61708_()) {
            case "facing", "axis", "horizontal_facing", "horizontal_axis", "rotation" -> true;
            default -> false;
        };
    }

    private static JsonObject blockFacts(Block block, boolean reduced) {
        var data = new JsonObject();
        var classes = new JsonArray();
        for (Class<?> c = block.getClass(); c != Object.class; c = c.getSuperclass()) classes.add(c.getName());
        data.add("class", classes);
        data.addProperty("item", ForgeRegistries.ITEMS.getKey(block.m_5456_()).toString());
        data.addProperty("explosion_resistance", block.m_7325_());
        data.addProperty("friction", block.m_49958_());
        data.addProperty("speed_factor", block.m_49961_());
        data.addProperty("jump_factor", block.m_49964_());
        var definition = block.m_49965_();
        var props = new JsonObject();
        for (var p : definition.m_61092_()) {
            var values = new JsonArray();
            if (reduced && !orientation(p)) {
                values.add(valueName(p, block.m_49966_().m_61143_(p)));
            } else {
                for (var value : p.m_6908_()) values.add(valueName(p, value));
            }
            props.add(p.m_61708_(), values);
        }
        data.add("properties", props);
        data.addProperty("default", stateKey(block.m_49966_()));
        var states = new JsonObject();
        variants: for (var state : definition.m_61056_()) {
            if (reduced) {
                for (var p : definition.m_61092_()) {
                    if (!orientation(p) && !state.m_61143_(p).equals(block.m_49966_().m_61143_(p))) {
                        continue variants;
                    }
                }
            }
            states.add(stateKey(state), stateFacts(state));
        }
        data.add("states", states);
        return data;
    }

    private static JsonObject stateFacts(BlockState s) {
        var state = new JsonObject();
        state.addProperty("hardness", s.m_60800_(EMPTY, ZERO));
        state.addProperty("emission", s.m_60791_());
        state.addProperty("requires_tool", s.m_60834_());
        state.addProperty("random_ticks", s.m_60823_());
        state.addProperty("map_color_id", s.m_284242_(EMPTY, ZERO).f_283805_);
        if (s.m_60799_() == RenderShape.INVISIBLE) state.addProperty("invisible", true);
        state.add("outline", boxes(s.m_60808_(EMPTY, ZERO)));
        state.add("collision", boxes(s.m_60812_(EMPTY, ZERO)));
        state.add("occlusion", s.m_60815_() ? boxes(s.m_60768_(EMPTY, ZERO)) : new JsonArray());
        var type = s.m_60827_();
        var sound = new JsonObject();
        sound.addProperty("volume", type.m_56773_());
        sound.addProperty("pitch", type.m_56774_());
        sound.addProperty("break", type.m_56775_().m_11660_().toString());
        sound.addProperty("step", type.m_56776_().m_11660_().toString());
        sound.addProperty("place", type.m_56777_().m_11660_().toString());
        sound.addProperty("hit", type.m_56778_().m_11660_().toString());
        sound.addProperty("fall", type.m_56779_().m_11660_().toString());
        state.add("sound", sound);
        return state;
    }

    private static String stateKey(BlockState state) {
        var key = new StringJoiner(",");
        for (var p : state.m_61147_()) key.add(p.m_61708_() + "=" + valueName(p, state.m_61143_(p)));
        return key.toString();
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    private static String valueName(Property p, Comparable value) {
        return p.m_6940_(value);
    }

    private static JsonArray boxes(VoxelShape shape) {
        var result = new JsonArray();
        for (var b : shape.m_83299_()) {
            result.add(JSON.toJsonTree(new double[] {b.f_82288_, b.f_82289_, b.f_82290_,
                    b.f_82291_, b.f_82292_, b.f_82293_}));
        }
        return result;
    }
}
