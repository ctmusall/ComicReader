package io.github.ctmusall.comicreader;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.ViewGroup;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;

/**
 * Gives the soft keyboard a real text field. NativeActivity hands the keyboard nothing to talk to, so it falls back to
 * raw key events: no space-bar cursor, paste, glide typing or autocorrect. This invisible EditText takes the keyboard
 * instead; Rust copies its text and selection into the focused egui field every frame, and sends egui's back when they
 * differ (a tap that moves the cursor, a hardware key). Touches still go to NativeActivity, which takes the window's
 * input queue. Selections are in code points, as egui counts them.
 */
public final class TextBridge {
    private static Field field;
    /** UI thread: the text is being set from Rust, not typed. */
    private static boolean applying;
    // The field as last typed, for poll(); guarded by TextBridge.class.
    private static String text = "";
    private static int start, end;
    private static boolean changed, enter;

    private static final class Field extends EditText {
        Field(Context c) {
            super(c);
        }

        @Override
        protected void onSelectionChanged(int s, int e) {
            super.onSelectionChanged(s, e);
            record();
        }
    }

    private static void record() {
        if (applying || field == null) return;
        String t = field.getText().toString();
        int s = Math.max(0, field.getSelectionStart()), e = Math.max(0, field.getSelectionEnd());
        synchronized (TextBridge.class) {
            text = t;
            start = t.codePointCount(0, Math.min(s, t.length()));
            end = t.codePointCount(0, Math.min(e, t.length()));
            changed = true;
        }
    }

    /** The clipboard's text, or null. */
    public static String clip(Activity a) {
        ClipboardManager cm = (ClipboardManager) a.getSystemService(Context.CLIPBOARD_SERVICE);
        ClipData c = cm.getPrimaryClip();
        if (c == null || c.getItemCount() == 0) return null;
        CharSequence t = c.getItemAt(0).coerceToText(a);
        return t == null ? null : t.toString();
    }

    public static void setClip(Activity a, String t) {
        ClipboardManager cm = (ClipboardManager) a.getSystemService(Context.CLIPBOARD_SERVICE);
        cm.setPrimaryClip(ClipData.newPlainText("Panel Peeper", t));
    }

    /**
     * Focus the hidden field holding this text and selection, and raise the keyboard. kind: 0 text, 1 password,
     * 2 multiline (Enter adds a line).
     */
    public static void show(Activity a, String t, int s, int e, int kind) {
        a.runOnUiThread(() -> {
            if (field == null) {
                field = new Field(a);
                field.setAlpha(0f);
                field.setBackground(null);
                field.addTextChangedListener(new TextWatcher() {
                    @Override public void beforeTextChanged(CharSequence c, int st, int n, int after) {}
                    @Override public void onTextChanged(CharSequence c, int st, int before, int n) {}
                    @Override public void afterTextChanged(Editable ed) { record(); }
                });
                // Enter / Done / Search on the keyboard: Rust sends egui an Enter key.
                field.setOnEditorActionListener((v, id, ev) -> {
                    synchronized (TextBridge.class) {
                        enter = true;
                    }
                    return true;
                });
                field.setImeOptions(EditorInfo.IME_ACTION_DONE | EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN);
                a.addContentView(field, new ViewGroup.LayoutParams(1, 1));
            }
            field.setInputType(kind == 1
                ? InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD
                : InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT
                    | (kind == 2 ? InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES : 0));
            set(t, s, e);
            field.setFocusableInTouchMode(true);
            field.requestFocus();
            InputMethodManager imm = (InputMethodManager) a.getSystemService(Context.INPUT_METHOD_SERVICE);
            imm.restartInput(field);
            imm.showSoftInput(field, 0);
        });
    }

    /** The egui field changed on its own (hardware key, a tap moving the cursor): match it. */
    public static void update(Activity a, String t, int s, int e) {
        a.runOnUiThread(() -> {
            if (field != null) set(t, s, e);
        });
    }

    public static void hide(Activity a) {
        a.runOnUiThread(() -> {
            if (field == null) return;
            InputMethodManager imm = (InputMethodManager) a.getSystemService(Context.INPUT_METHOD_SERVICE);
            imm.hideSoftInputFromWindow(field.getWindowToken(), 0);
            field.clearFocus();
        });
    }

    /** "start,end,enter,text" if the field changed since the last call, else null. */
    public static synchronized String poll() {
        if (!changed && !enter) return null;
        String r = start + "," + end + "," + (enter ? 1 : 0) + "," + text;
        changed = false;
        enter = false;
        return r;
    }

    private static void set(String t, int s, int e) {
        applying = true;
        if (!field.getText().toString().equals(t)) field.setText(t);
        int n = t.codePointCount(0, t.length());
        field.setSelection(t.offsetByCodePoints(0, Math.min(s, n)), t.offsetByCodePoints(0, Math.min(e, n)));
        applying = false;
        synchronized (TextBridge.class) {
            text = t;
            start = Math.min(s, n);
            end = Math.min(e, n);
            changed = false;
        }
    }
}
