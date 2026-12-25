package dev.horizonlab.forge1201;

import com.google.gson.Gson;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import net.minecraft.core.RegistryAccess;
import net.minecraft.resources.ResourceLocation;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraftforge.fml.ModList;
import net.minecraftforge.registries.ForgeRegistries;

/** Static, deterministic pressing recipes from the same resource packs as the item tags.
 * The bootstrap has no server datapack reload, so tag membership comes from Content. */
public final class Pressing {
    private static volatile String table = "{}";

    private Pressing() {}

    public static String recipes() { return table; }

    static void load(ResourceManager resources, Map<String, TreeSet<String>> tags) throws IOException {
        var serializer = ForgeRegistries.RECIPE_SERIALIZERS.getValue(
                ResourceLocation.fromNamespaceAndPath("create", "pressing"));
        if (serializer == null) return;
        var recipes = new TreeMap<String, String[]>();
        var conflicts = new TreeSet<String>();
        var files = resources.m_214159_("recipes", key -> key.m_135815_().endsWith(".json")
                && !key.m_135827_().equals("minecraft"));
        for (var entry : files.entrySet()) {
            var path = entry.getKey();
            try (var reader = entry.getValue().m_215508_()) {
                var value = JsonParser.parseReader(reader);
                if (!value.isJsonObject()) continue;
                JsonObject json = value.getAsJsonObject();
                if (!json.has("type") || !"create:pressing".equals(json.get("type").getAsString())
                        || !enabled(json)) continue;
                var in = json.getAsJsonArray("ingredients");
                var out = json.getAsJsonArray("results");
                if (in == null || in.size() != 1 || out == null || out.size() != 1) continue;
                var result = out.get(0).getAsJsonObject();
                if (!result.keySet().equals(Set.of("item"))) continue;
                var inputs = new TreeSet<String>();
                if (!expand(in.get(0), tags, inputs) || inputs.isEmpty()) continue;
                String file = path.m_135815_();
                var id = ResourceLocation.fromNamespaceAndPath(path.m_135827_(),
                        file.substring("recipes/".length(), file.length() - ".json".length()));
                // Use the mod's registered serializer, including its validation of the output.
                var recipe = serializer.m_6729_(id, json);
                var stack = recipe.m_8043_(RegistryAccess.f_243945_);
                var item = ForgeRegistries.ITEMS.getKey(stack.m_41720_());
                if (stack.m_41613_() != 1 || stack.m_41782_() || item == null
                        || !item.toString().equals(result.get("item").getAsString())) continue;
                for (String input : inputs) {
                    var previous = recipes.putIfAbsent(input, new String[]{item.toString(), id.toString()});
                    if (previous != null && !previous[0].equals(item.toString())) conflicts.add(input);
                }
            } catch (RuntimeException e) {
                System.err.println("Horizon: skipping unsupported recipe " + path + " (" + e + ")");
            }
        }
        // Ambiguous outputs need the server's recipe manager and ordering rules.
        conflicts.forEach(recipes::remove);
        table = new Gson().toJson(recipes);
    }

    private static boolean enabled(JsonObject json) {
        if (!Set.of("type", "ingredients", "results", "conditions").containsAll(json.keySet())) return false;
        if (!json.has("conditions")) return true;
        for (var element : json.getAsJsonArray("conditions")) {
            var condition = element.getAsJsonObject();
            if (!"forge:mod_loaded".equals(condition.get("type").getAsString())
                    || !ModList.get().isLoaded(condition.get("modid").getAsString())) return false;
        }
        return true;
    }

    static boolean expand(JsonElement value, Map<String, TreeSet<String>> tags, Set<String> inputs) {
        if (value.isJsonArray()) {
            for (var element : value.getAsJsonArray()) if (!expand(element, tags, inputs)) return false;
            return true;
        }
        if (!value.isJsonObject()) return false;
        var ingredient = value.getAsJsonObject();
        if (ingredient.size() != 1) return false;
        if (ingredient.has("tag")) {
            var ids = tags.get(ingredient.get("tag").getAsString());
            if (ids != null) inputs.addAll(ids);
            return true;
        }
        if (!ingredient.has("item")) return false;
        String id = ingredient.get("item").getAsString();
        var key = ResourceLocation.m_135820_(id);
        if (key != null && ForgeRegistries.ITEMS.containsKey(key)) inputs.add(key.toString());
        return true;
    }
}
