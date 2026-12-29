package io.github.aether_share;

import android.content.ContentResolver;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.OpenableColumns;
import android.system.Os;
import android.system.OsConstants;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONArray;

/** Turns what other apps hand out into open files for the engine. Nothing is copied unless there is no other way. */
final class Files {
    private static final int MOST = 20_000; // one open file each

    private final ContentResolver from;
    private final Context context;
    private final JSONArray names = new JSONArray();
    private final List<Integer> fds = new ArrayList<>();

    private Files(Context c) { context = c; from = c.getContentResolver(); }

    /** The name the engine knows it by. */
    static String file(Context c, Uri u) throws Exception {
        // Another app could name one of our own files here, such as the key
        if (!ContentResolver.SCHEME_CONTENT.equals(u.getScheme()) || c.getPackageName().equals(u.getAuthority())) throw new IOException(c.getString(R.string.cannot));
        Files f = new Files(c);
        String name = null;
        try (Cursor q = f.from.query(u, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (q != null && q.moveToFirst()) name = q.getString(0);
        } catch (RuntimeException e) { /* some do not know their names */ }
        if (name == null || name.isEmpty()) name = u.getLastPathSegment() == null ? "file" : u.getLastPathSegment();
        return f.finish(() -> f.open(u), new JSONArray().put(name.replace('/', '_')));
    }
    static String folder(Context c, Uri tree) throws Exception {
        Files f = new Files(c);
        String id = DocumentsContract.getTreeDocumentId(tree), name = "folder";
        try (Cursor q = f.from.query(DocumentsContract.buildDocumentUriUsingTree(tree, id), new String[] {Document.COLUMN_DISPLAY_NAME}, null, null, null)) {
            if (q != null && q.moveToFirst() && q.getString(0) != null) name = q.getString(0);
        }
        JSONArray top = new JSONArray().put(name.replace('/', '_'));
        return f.finish(() -> { f.walk(tree, id, top); return -1; }, top);
    }

    private interface Work { int run() throws Exception; }
    private String finish(Work w, JSONArray top) throws Exception {
        try {
            names.put(top);
            fds.add(-1);
            fds.set(0, w.run());
        } catch (Exception e) {
            for (int fd : fds) if (fd >= 0) ParcelFileDescriptor.adoptFd(fd).close();
            throw e;
        }
        return (String) Native.ok(Native.add(names.toString(), fds.stream().mapToInt(i -> i).toArray()));
    }
    private void walk(Uri tree, String id, JSONArray place) throws Exception {
        List<String> inside = new ArrayList<>();
        List<JSONArray> places = new ArrayList<>();
        String[] want = {Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE};
        try (Cursor q = from.query(DocumentsContract.buildChildDocumentsUriUsingTree(tree, id), want, null, null, null)) {
            while (q != null && q.moveToNext()) {
                if (fds.size() >= MOST) throw new IOException(context.getString(R.string.too_many, MOST));
                JSONArray p = new JSONArray(place.toString()).put(q.getString(1).replace('/', '_'));
                boolean dir = Document.MIME_TYPE_DIR.equals(q.getString(2));
                int fd = dir ? -1 : open(DocumentsContract.buildDocumentUriUsingTree(tree, q.getString(0)));
                names.put(p);
                fds.add(fd);
                if (dir) { inside.add(q.getString(0)); places.add(p); }
            }
        }
        for (int i = 0; i < inside.size(); i++) walk(tree, inside.get(i), places.get(i));
    }
    private int open(Uri u) throws Exception {
        ParcelFileDescriptor p = from.openFileDescriptor(u, "r");
        if (p == null) throw new IOException(context.getString(R.string.cannot));
        if (OsConstants.S_ISREG(Os.fstat(p.getFileDescriptor()).st_mode)) return p.detachFd();
        // A pipe, as from cloud storage: it cannot be read twice, so a copy has to do
        File tmp = File.createTempFile("send", null, context.getCacheDir());
        try (InputStream in = new ParcelFileDescriptor.AutoCloseInputStream(p); FileOutputStream out = new FileOutputStream(tmp)) {
            in.transferTo(out);
            out.close();
            return ParcelFileDescriptor.open(tmp, ParcelFileDescriptor.MODE_READ_ONLY).detachFd();
        } finally { tmp.delete(); } // stays readable for as long as it is open
    }
}
