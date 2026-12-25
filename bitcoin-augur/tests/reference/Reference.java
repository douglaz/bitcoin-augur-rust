import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Duration;
import java.time.Instant;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import xyz.block.augur.FeeEstimate;
import xyz.block.augur.FeeEstimator;
import xyz.block.augur.MempoolSnapshot;
import xyz.block.augur.MempoolTransaction;

/** Runs Block's published jar on a scenario file: java Reference.java SCENARIOS ANSWERS */
public class Reference {
  static final List<Double> PROBABILITIES = FeeEstimator.Companion.getDEFAULT_PROBABILITIES();
  static final StringBuilder out = new StringBuilder("floor\tscenario\tblocks\t5%\t20%\t50%\t80%\t95%\n");

  public static void main(String[] args) throws Exception {
    List<String> lines = Files.readAllLines(Path.of(args[0]));
    for (double floor : new double[] {1.0, 0.1}) {
      FeeEstimator estimator = new FeeEstimator(
          PROBABILITIES, FeeEstimator.Companion.getDEFAULT_BLOCK_TARGETS(),
          Duration.ofMinutes(30), Duration.ofHours(24), floor);
      run(estimator, floor, lines);
    }
    Files.writeString(Path.of(args[1]), out);
  }

  static void run(FeeEstimator estimator, double floor, List<String> lines) {
    int i = 0;
    while (i < lines.size()) {
      String[] scenario = lines.get(i++).split("\t");
      double target = Double.parseDouble(scenario[2]);
      List<MempoolSnapshot> snapshots = new ArrayList<>();
      while (i < lines.size() && lines.get(i).startsWith("N")) {
        String[] head = lines.get(i++).split("\t");
        int height = Integer.parseInt(head[1]);
        Instant time = Instant.ofEpochMilli(Long.parseLong(head[2]));
        List<MempoolTransaction> transactions = new ArrayList<>();
        Map<Integer, Long> buckets = new TreeMap<>();
        for (; i < lines.size() && "TB".indexOf(lines.get(i).charAt(0)) >= 0; i++) {
          String[] f = lines.get(i).split("\t");
          if (f[0].equals("T")) transactions.add(new MempoolTransaction(Long.parseLong(f[1]), Long.parseLong(f[2])));
          else buckets.put(Integer.parseInt(f[1]), Long.parseLong(f[2]));
        }
        snapshots.add(buckets.isEmpty()
            ? MempoolSnapshot.Companion.fromMempoolTransactions(transactions, height, time)
            : new MempoolSnapshot(height, time, buckets));
      }
      FeeEstimate estimate = estimator.calculateEstimates(snapshots, target > 0 ? target : null);
      for (var blocks : new TreeMap<>(estimate.getEstimates()).entrySet()) {
        out.append(floor).append('\t').append(scenario[1]).append('\t').append(blocks.getKey());
        for (double probability : PROBABILITIES) {
          Double fee = blocks.getValue().getProbabilities().get(probability);
          out.append('\t').append(fee == null ? "-" : fee);
        }
        out.append('\n');
      }
    }
  }
}
