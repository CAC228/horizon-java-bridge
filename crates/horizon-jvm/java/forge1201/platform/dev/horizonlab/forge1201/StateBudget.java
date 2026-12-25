package dev.horizonlab.forge1201;

import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashSet;
import java.util.Set;

/** Optional export limit for a new world. Never changes the Forge registry. */
final class StateBudget {
    private record Entry(String id, int saved) {}
    private final ArrayList<Entry> entries = new ArrayList<>();
    private long total;

    void add(String id, int original, int projected) {
        total += original;
        if (original > projected) entries.add(new Entry(id, original - projected));
    }

    Set<String> select(int limit) {
        if (limit <= 0 || total <= limit) return Set.of();
        entries.sort(Comparator.comparingInt(Entry::saved).reversed().thenComparing(Entry::id));
        long count = total;
        var reduced = new HashSet<String>();
        for (var entry : entries) {
            if (count <= limit) break;
            reduced.add(entry.id);
            count -= entry.saved;
        }
        if (count > limit) {
            throw new IllegalArgumentException("Forge state budget " + limit
                    + " cannot hold the protected blocks and orientations (" + count + ")");
        }
        System.err.println("Horizon: Forge state budget " + total + " -> " + count
                + " states for export, " + reduced.size() + " blocks limited to default and orientation");
        return reduced;
    }
}
