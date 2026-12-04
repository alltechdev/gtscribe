package dev.alltech.gtscribe;

/** A failed or aborted recognition. */
public class GtscribeException extends Exception {
    private static final long serialVersionUID = 1L;

    public static final int PROTOCOL = 1;
    public static final int HTTP = 2;
    public static final int PROXY = 3;
    public static final int TLS = 4;
    public static final int IO = 5;
    public static final int TIMEOUT = 6;
    public static final int CANCELLED = 7;
    public static final int CALLBACK = 8;
    public static final int ARGUMENT = 9;

    private final int code;

    public GtscribeException(int code, String message) {
        super(message);
        this.code = code;
    }

    /** One of the constants in this class. */
    public int getCode() {
        return code;
    }

    public boolean isCancelled() {
        return code == CANCELLED;
    }

    public boolean isTimeout() {
        return code == TIMEOUT;
    }
}
