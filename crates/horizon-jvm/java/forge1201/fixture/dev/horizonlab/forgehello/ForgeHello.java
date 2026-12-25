package dev.horizonlab.forgehello;

import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraftforge.fml.common.Mod;
import net.minecraftforge.fml.event.lifecycle.FMLCommonSetupEvent;
import net.minecraftforge.fml.javafmlmod.FMLJavaModLoadingContext;
import net.minecraftforge.registries.DeferredRegister;
import net.minecraftforge.registries.ForgeRegistries;

/** Independent Forge mod. No bridge imports or registry entries from a data pack. */
@Mod("forgehello")
public final class ForgeHello {
    public ForgeHello(FMLJavaModLoadingContext context) {
        var bus = context.getModEventBus();
        var blocks = DeferredRegister.create(ForgeRegistries.BLOCKS, "forgehello");
        var items = DeferredRegister.create(ForgeRegistries.ITEMS, "forgehello");
        // Properties.of().strength(2.5F, 4F).lightLevel(...), Item.Properties.stacksTo(16).
        var lamp = blocks.register("lamp", () -> new Block(BlockBehaviour.Properties.m_284310_()
                .m_60913_(2.5F, 4F).m_60953_(s -> 12)));
        items.register("lamp", () -> new BlockItem(lamp.get(), new Item.Properties()));
        items.register("gear", () -> new Item(new Item.Properties().m_41487_(16)));
        blocks.register(bus);
        items.register(bus);
        bus.addListener((FMLCommonSetupEvent event) -> event.enqueueWork(() -> {
            if (!lamp.isPresent()) throw new IllegalStateException("Missing lamp");
            System.out.println("[forgehello] common setup: " + lamp.getId());
        }));
    }
}
