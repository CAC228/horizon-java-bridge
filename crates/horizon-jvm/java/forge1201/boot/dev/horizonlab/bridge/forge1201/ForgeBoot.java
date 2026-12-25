package dev.horizonlab.bridge.forge1201;

import java.util.concurrent.CompletableFuture;
import java.util.concurrent.TimeUnit;

/** Java 17 entrypoint on the system class path. ModLauncher creates a separate module layer
 * for the transformed game and the mods. Only JDK types cross that boundary. */
public final class ForgeBoot {
    private static final CompletableFuture<Class<?>> PLATFORM = new CompletableFuture<>();

    private ForgeBoot() {}

    public static String start(String[] args) throws Exception {
        if (Runtime.version().feature() != 17) {
            throw new IllegalStateException("Forge 1.20.1 prototype needs Java 17");
        }
        Thread thread = new Thread(() -> {
            try {
                Class.forName("cpw.mods.bootstraplauncher.BootstrapLauncher")
                        .getMethod("main", String[].class).invoke(null, (Object) args);
                PLATFORM.completeExceptionally(new IllegalStateException("Forge returned before platform setup"));
            } catch (Throwable t) {
                PLATFORM.completeExceptionally(t);
            }
        }, "Horizon Forge 1.20.1");
        thread.setDaemon(true);
        thread.start();
        Class<?> platform = PLATFORM.get(5, TimeUnit.MINUTES);
        return (String) platform.getMethod("report").invoke(null);
    }

    /** Called on Forge's thread after common setup. Keep its module layer alive for JNI. */
    public static void ready(Class<?> platform) throws InterruptedException {
        PLATFORM.complete(platform);
        Thread.sleep(Long.MAX_VALUE);
    }

    public static Class<?> gameClass(String name) throws Exception {
        ClassLoader loader = PLATFORM.get().getClassLoader();
        return Class.forName(name.replace('/', '.'), true, loader);
    }
}
