package dev.horizonlab.forge1201;

import com.google.gson.Gson;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.util.ArrayList;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import net.minecraft.resources.ResourceLocation;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraftforge.registries.ForgeRegistries;

/** Only simple, unconditional food recipes. Resolve the item tags during the Forge export. */
public final class Cooking {
    private static volatile String table = "[]";
    private record Dish(ArrayList<Set<String>> slots, String item, int count, int ticks, String vessel) {}
    private Cooking() {}
    public static String recipes() { return table; }

    static void load(ResourceManager resources, Map<String, TreeSet<String>> tags) throws IOException {
        var dishes = new ArrayList<Dish>();
        var files = resources.m_214159_("recipes", key -> key.m_135827_().equals("farmersdelight")
                && key.m_135815_().startsWith("recipes/cooking/") && key.m_135815_().endsWith(".json"));
        for (var entry : new java.util.TreeMap<>(files).entrySet()) {
            try (var reader = entry.getValue().m_215508_()) {
                var json = JsonParser.parseReader(reader).getAsJsonObject();
                if (!"farmersdelight:cooking".equals(json.get("type").getAsString())
                        || !Set.of("type", "ingredients", "cookingtime", "experience", "recipe_book_tab",
                            "container", "result").containsAll(json.keySet())) continue;
                var slots = new ArrayList<Set<String>>();
                for (var ingredient : json.getAsJsonArray("ingredients")) {
                    var choices = new TreeSet<String>();
                    if (!Pressing.expand(ingredient, tags, choices) || choices.isEmpty()) {
                        slots.clear();
                        break;
                    }
                    slots.add(choices);
                }
                if (slots.isEmpty() || slots.size() > 6) continue;
                var result = json.getAsJsonObject("result");
                if (!Set.of("item", "count").containsAll(result.keySet())) continue;
                var id = ResourceLocation.m_135820_(result.get("item").getAsString());
                int count = result.has("count") ? result.get("count").getAsInt() : 1;
                int ticks = json.get("cookingtime").getAsInt();
                if (id == null || !ForgeRegistries.ITEMS.containsKey(id)
                        || ticks < 1 || count < 1 || count > 64) continue;
                String vessel = "";
                if (json.has("container")) {
                    var required = json.getAsJsonObject("container");
                    if (!required.keySet().equals(Set.of("item"))) continue;
                    vessel = required.get("item").getAsString();
                } else {
                    var stack = ForgeRegistries.ITEMS.getValue(id).m_7968_();
                    var remainder = stack.getCraftingRemainingItem();
                    if (!remainder.m_41619_()) {
                        vessel = ForgeRegistries.ITEMS.getKey(remainder.m_41720_()).toString();
                    }
                }
                dishes.add(new Dish(slots, id.toString(), count, ticks, vessel));
            } catch (RuntimeException e) {
                System.err.println("Horizon: skipping unsupported food recipe " + entry.getKey() + " (" + e + ")");
            }
        }
        table = new Gson().toJson(dishes);
        System.err.println("Horizon: loaded " + dishes.size() + " Farmer's Delight pot recipes");
    }
}
