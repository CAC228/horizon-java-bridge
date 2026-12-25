package dev.horizonlab.forge1201.mixin;

import dev.horizonlab.forge1201.Platform;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.Main;
import net.minecraftforge.server.loading.ServerModLoader;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** Load registries and run the FML lifecycle only. No server, port, EULA or world. */
@Mixin(value = Main.class, remap = false)
public abstract class ServerMainMixin {
    @Inject(method = "main", at = @At("HEAD"), cancellable = true, remap = false)
    private static void horizon$loadMods(String[] args, CallbackInfo ci) throws Exception {
        SharedConstants.m_142977_(); // tryDetectVersion
        Bootstrap.m_135870_();       // bootStrap
        Bootstrap.m_135889_();       // validate
        ServerModLoader.load();
        Class.forName("dev.horizonlab.bridge.forge1201.ForgeBoot", true, ClassLoader.getSystemClassLoader())
                .getMethod("ready", Class.class).invoke(null, Platform.class);
        ci.cancel();
    }
}
