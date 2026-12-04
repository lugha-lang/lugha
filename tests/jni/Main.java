// Calls tests/jni/words.la through the Java class `--jni-lang java` writes.
import com.example.Words;

public class Main {
    public static void main(String[] args) {
        System.out.println(Words.wordCount("the quick brown fox"));
        System.out.println(Words.greet(null));
        System.out.println(Words.echo("é𝄞a").length());
        try {
            Words.echo(null);
            System.out.println("not reached");
        } catch (NullPointerException e) {
            System.out.println("null: " + e.getMessage());
        }
        try {
            Words.pick(7);
            System.out.println("not reached");
        } catch (Words.Panic e) {
            System.out.println("Panic: " + e.getMessage());
        }
        System.out.println(Words.pick(2));
        long t = Words.openTally("laps", 3L);
        System.out.println(Words.describe(t));
        Words.releaseHeld(t);
        long quiet = Words.openScope();
        System.out.println(Words.closeScope(quiet));
        long failing = Words.openScope();
        Words.crash(failing, "kaboom");
        System.out.println(Words.closeScope(failing).startsWith("task `boom` panicked: kaboom"));
        try {
            Words.closeScope(failing);
            System.out.println("not reached");
        } catch (Words.Panic e) {
            System.out.println("Panic: " + e.getMessage());
        }
        byte[] r = Words.reversed(new byte[] {1, 2, -1});
        System.out.println(r[0] + " " + r[1] + " " + r[2]);
        System.out.println(Words.picture(2) == null);
        try {
            Words.reversed(null);
            System.out.println("not reached");
        } catch (NullPointerException e) {
            System.out.println("null: " + e.getMessage());
        }
    }
}
