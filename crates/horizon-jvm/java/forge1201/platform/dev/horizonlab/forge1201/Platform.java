package dev.horizonlab.forge1201;

import com.google.gson.Gson;
import java.util.Map;
import java.util.TreeMap;
import java.util.TreeSet;
import net.minecraftforge.fml.ModList;
import net.minecraftforge.fml.common.Mod;
import net.minecraftforge.registries.ForgeRegistries;
import net.minecraftforge.registries.IForgeRegistry;

/** Query the live registries, including entries registered in code, after FML has loaded. */
@Mod("horizon_forge1201")
public final class Platform {
    private static TreeSet<String> added(IForgeRegistry<?> registry) {
        var ids = new TreeSet<String>();
        for (var key : registry.getKeys()) {
            String id = key.toString();
            if (!id.startsWith("minecraft:") && !id.startsWith("forge:")) ids.add(id);
        }
        return ids;
    }

    public static String report() {
        var mods = new TreeMap<String, String>();
        for (var mod : ModList.get().getMods()) mods.put(mod.getModId(), mod.getVersion().toString());
        return new Gson().toJson(Map.of("mods", mods, "blocks", added(ForgeRegistries.BLOCKS),
                "items", added(ForgeRegistries.ITEMS), "fluids", added(ForgeRegistries.FLUIDS),
                "entities", added(ForgeRegistries.ENTITY_TYPES)));
    }
}
