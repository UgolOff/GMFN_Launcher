import java.awt.AWTEvent;
import java.awt.Frame;
import java.awt.Toolkit;
import java.awt.event.AWTEventListener;
import java.awt.event.WindowEvent;
import java.util.Arrays;

// Early clients create an AWT frame and ignore both --fullscreen and options.txt.
// Rebuild the bundled class with: javac --release 8 -g:none GmfnLegacyFullscreen.java
public final class GmfnLegacyFullscreen implements AWTEventListener {
    public static void main(String[] args) throws Exception {
        Toolkit.getDefaultToolkit().addAWTEventListener(new GmfnLegacyFullscreen(), AWTEvent.WINDOW_EVENT_MASK);
        Class.forName(args[0]).getMethod("main", String[].class)
            .invoke(null, (Object) Arrays.copyOfRange(args, 1, args.length));
    }

    @Override
    public void eventDispatched(AWTEvent event) {
        if (event.getID() != WindowEvent.WINDOW_OPENED || !(event.getSource() instanceof Frame)) return;
        Frame frame = (Frame) event.getSource();
        if (!frame.getTitle().startsWith("Minecraft")) return;
        Toolkit.getDefaultToolkit().removeAWTEventListener(this);
        frame.getGraphicsConfiguration().getDevice().setFullScreenWindow(frame);
    }
}
