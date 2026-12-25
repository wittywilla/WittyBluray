// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.bdj;

import java.lang.reflect.Method;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;

/**
 * What a disc's code may touch. A disc is untrusted input, and BD-J is code: so
 * its classes load through DiscLoader, which consults this default-deny list.
 * A class that is not listed cannot be linked by disc code at all, whatever
 * tricks it tries, because the JVM asks the defining loader to resolve every
 * name. Reflection, class loading, processes, native code, sockets and raw file
 * access are not listed; the ones discs legitimately need are renamed to shims
 * that check what they are asked to do.
 *
 * The list allows whole classes, and a newer Java adds methods to them. Those
 * that would lead out are refused one by one (refusedCall). When the bundled
 * Java moves on, read what its classes gained. Nothing here rests on a
 * SecurityManager or a policy file: Java 24 and later have neither.
 */
final class Sandbox {
    private Sandbox() {}

    /** JDK classes replaced in a disc's class files by their checked versions. */
    static final Map<String, String> RENAME = new HashMap<String, String>();
    static {
        String[][] r = {
            {"java/io/File", "File"}, {"java/io/FileInputStream", "FileInputStream"}, {"java/io/FileOutputStream", "FileOutputStream"},
            {"java/io/FileReader", "FileReader"}, {"java/io/FileWriter", "FileWriter"}, {"java/io/RandomAccessFile", "RandomAccessFile"},
            {"java/io/FilenameFilter", "FilenameFilter"}, {"java/io/FileFilter", "FileFilter"},
            {"java/io/PrintStream", "PrintStream"}, {"java/io/PrintWriter", "PrintWriter"},
            {"java/lang/System", "System"}, {"java/lang/Runtime", "Runtime"}, {"java/lang/ClassLoader", "Loader"},
            {"java/net/URL", "URL"}, {"java/net/Socket", "Socket"}, {"java/net/InetAddress", "InetAddress"},
            {"java/awt/Toolkit", "Toolkit"},
            {"javax/xml/parsers/DocumentBuilderFactory", "DocumentBuilderFactory"}, {"javax/xml/parsers/DocumentBuilder", "DocumentBuilder"},
            {"javax/xml/parsers/SAXParserFactory", "SAXParserFactory"}, {"javax/xml/parsers/SAXParser", "SAXParser"},
            {"org/xml/sax/XMLReader", "XMLReader"},
        };
        for (int i = 0; i < r.length; i++) RENAME.put(r[i][0], "witty/shim/" + r[i][1]);
        // Inter-application communication names these. The bundled Java has no RMI.
        String[] rmi = {"Remote", "RemoteException", "NotBoundException", "AlreadyBoundException", "AccessException", "ServerException", "ServerError",
            "NoSuchObjectException", "MarshalException", "UnmarshalException", "UnexpectedException"};
        for (int i = 0; i < rmi.length; i++) RENAME.put("java/rmi/" + rmi[i], "witty/shim/rmi/" + rmi[i]);
    }

    private static final Set<String> EXACT = new HashSet<String>();
    /**
     * Whole packages, only where every class in them is harmless. Before adding one,
     * read all its classes: the XML packages fetch what a document names, and
     * java.awt.color.ICC_Profile reads and writes any file.
     */
    private static final String[] PACKAGES = {
        "java.lang.ref.", "java.math.", "java.text.", "java.util.concurrent.", "java.awt.event.", "java.awt.image.", "java.awt.geom.",
        "java.awt.font.", "java.util.regex.", "org.w3c.dom.traversal.", "org.w3c.dom.events.", "org.w3c.dom.ranges.",
    };
    /** Classes of those packages that aren't harmless: they start threads that belong to no application. */
    private static final String[] NOT_THESE = {"java.util.concurrent.StructuredTaskScope", "java.util.concurrent.StructureViolationException"};
    /** Methods newer than any disc, by name and descriptor, whatever class they are called on (a subclass has them too). */
    private static final Set<String> REFUSED = new HashSet<String>();
    static {
        // Virtual threads are outside the applications' thread groups and the count of threads.
        REFUSED.add("startVirtualThread(Ljava/lang/Runnable;)Ljava/lang/Thread;");
        REFUSED.add("newVirtualThreadPerTaskExecutor()Ljava/util/concurrent/ExecutorService;");
        // Ways from a class to others the list doesn't have.
        REFUSED.add("getNestHost()Ljava/lang/Class;");
        REFUSED.add("getNestMembers()[Ljava/lang/Class;");
        REFUSED.add("getPermittedSubclasses()[Ljava/lang/Class;");
        REFUSED.add("getClassContext()[Ljava/lang/Class;");
        // Not here: org.w3c.dom.DOMConfiguration, which can have a document checked against a schema from any place.
        String[] xml = {"java.awt.color.ColorSpace", "java.awt.color.CMMException", "java.awt.color.ProfileDataException",
            "javax.xml.parsers.ParserConfigurationException", "javax.xml.parsers.FactoryConfigurationError",
            "org.w3c.dom.Attr", "org.w3c.dom.CDATASection", "org.w3c.dom.CharacterData", "org.w3c.dom.Comment", "org.w3c.dom.DOMError", "org.w3c.dom.DOMErrorHandler", "org.w3c.dom.DOMException",
            "org.w3c.dom.DOMImplementation", "org.w3c.dom.DOMLocator", "org.w3c.dom.DOMStringList", "org.w3c.dom.Document", "org.w3c.dom.DocumentFragment", "org.w3c.dom.DocumentType", "org.w3c.dom.Element", "org.w3c.dom.Entity",
            "org.w3c.dom.EntityReference", "org.w3c.dom.NameList", "org.w3c.dom.NamedNodeMap", "org.w3c.dom.Node", "org.w3c.dom.NodeList", "org.w3c.dom.Notation", "org.w3c.dom.ProcessingInstruction", "org.w3c.dom.Text", "org.w3c.dom.TypeInfo", "org.w3c.dom.UserDataHandler",
            "org.xml.sax.AttributeList", "org.xml.sax.Attributes", "org.xml.sax.ContentHandler", "org.xml.sax.DTDHandler", "org.xml.sax.DocumentHandler", "org.xml.sax.EntityResolver", "org.xml.sax.ErrorHandler", "org.xml.sax.HandlerBase",
            "org.xml.sax.InputSource", "org.xml.sax.Locator", "org.xml.sax.SAXException", "org.xml.sax.SAXNotRecognizedException", "org.xml.sax.SAXNotSupportedException", "org.xml.sax.SAXParseException",
            "org.xml.sax.helpers.AttributeListImpl", "org.xml.sax.helpers.AttributesImpl", "org.xml.sax.helpers.DefaultHandler", "org.xml.sax.helpers.LocatorImpl", "org.xml.sax.helpers.NamespaceSupport",
            "org.xml.sax.ext.Attributes2", "org.xml.sax.ext.Attributes2Impl", "org.xml.sax.ext.DeclHandler", "org.xml.sax.ext.DefaultHandler2", "org.xml.sax.ext.EntityResolver2", "org.xml.sax.ext.LexicalHandler", "org.xml.sax.ext.Locator2", "org.xml.sax.ext.Locator2Impl"};
        for (int i = 0; i < xml.length; i++) EXACT.add(xml[i]);
        String[] lang = {"Object", "String", "StringBuffer", "StringBuilder", "CharSequence", "Comparable", "Runnable", "Cloneable", "Iterable", "AutoCloseable",
            "Math", "StrictMath", "Number", "Integer", "Long", "Short", "Byte", "Character", "Boolean", "Float", "Double", "Void", "Enum",
            "Thread", "Thread$State", "Thread$UncaughtExceptionHandler", "ThreadGroup", "ThreadLocal", "InheritableThreadLocal", "Throwable", "Class", "StackTraceElement",
            "Deprecated", "Override", "SuppressWarnings", "SecurityManager", "Character$Subset", "Character$UnicodeBlock"};
        for (int i = 0; i < lang.length; i++) EXACT.add("java.lang." + lang[i]);
        String[] io = {"InputStream", "OutputStream", "ByteArrayInputStream", "ByteArrayOutputStream", "BufferedInputStream", "BufferedOutputStream",
            "DataInputStream", "DataOutputStream", "DataInput", "DataOutput", "FilterInputStream", "FilterOutputStream", "PushbackInputStream", "SequenceInputStream",
            "Reader", "Writer", "BufferedReader", "BufferedWriter", "InputStreamReader", "OutputStreamWriter", "StringReader", "StringWriter", "CharArrayReader", "CharArrayWriter",
            "FilterReader", "FilterWriter", "PushbackReader", "LineNumberReader", "StreamTokenizer", "Serializable", "Closeable", "Flushable", "Externalizable",
            "IOException", "EOFException", "FileNotFoundException", "InterruptedIOException", "UnsupportedEncodingException", "UTFDataFormatException", "CharConversionException", "NotSerializableException"};
        for (int i = 0; i < io.length; i++) EXACT.add("java.io." + io[i]);
        String[] util = {"AbstractCollection", "AbstractList", "AbstractMap", "AbstractSet", "AbstractSequentialList", "AbstractQueue", "ArrayList", "ArrayDeque", "Arrays", "BitSet", "Calendar", "Collection", "Collections",
            "Comparator", "ConcurrentModificationException", "Currency", "Date", "Deque", "Dictionary", "EmptyStackException", "Enumeration", "EventListener", "EventListenerProxy", "EventObject",
            "GregorianCalendar", "HashMap", "HashSet", "Hashtable", "IdentityHashMap", "Iterator", "LinkedHashMap", "LinkedHashSet", "LinkedList", "List", "ListIterator", "ListResourceBundle",
            "Locale", "Map", "Map$Entry", "MissingResourceException", "NavigableMap", "NavigableSet", "NoSuchElementException", "Observable", "Observer", "PriorityQueue", "Properties", "PropertyResourceBundle",
            "Queue", "Random", "RandomAccess", "ResourceBundle", "Set", "SimpleTimeZone", "SortedMap", "SortedSet", "Stack", "StringTokenizer", "TimeZone", "Timer", "TimerTask", "TooManyListenersException",
            "TreeMap", "TreeSet", "UUID", "Vector", "WeakHashMap", "zip.Adler32", "zip.CRC32", "zip.Checksum", "zip.CheckedInputStream", "zip.CheckedOutputStream", "zip.DataFormatException", "zip.Deflater", "zip.DeflaterOutputStream",
            "zip.GZIPInputStream", "zip.GZIPOutputStream", "zip.Inflater", "zip.InflaterInputStream", "zip.ZipEntry", "zip.ZipException", "zip.ZipInputStream", "zip.ZipOutputStream"};
        for (int i = 0; i < util.length; i++) EXACT.add("java.util." + util[i]);
        String[] sec = {"java.security.AccessController", "java.security.PrivilegedAction", "java.security.PrivilegedExceptionAction", "java.security.PrivilegedActionException",
            "java.security.AccessControlException", "java.security.Permission", "java.security.BasicPermission", "java.security.MessageDigest", "java.security.DigestException",
            "java.security.NoSuchAlgorithmException", "java.security.GeneralSecurityException", "java.security.SecureRandom", "java.security.Principal", "java.security.cert.Certificate",
            "java.security.cert.CertificateException", "java.security.cert.X509Certificate", "javax.security.auth.x500.X500Principal",
            "java.net.URLEncoder", "java.net.URLDecoder", "java.net.URI", "java.net.MalformedURLException", "java.net.URISyntaxException", "java.net.SocketException", "java.net.UnknownHostException", "java.net.ConnectException",
            "java.lang.reflect.Array", "java.lang.reflect.InvocationTargetException",
            "java.nio.ByteBuffer", "java.nio.Buffer", "java.nio.ByteOrder", "java.nio.CharBuffer", "java.nio.IntBuffer", "java.nio.BufferUnderflowException", "java.nio.BufferOverflowException", "java.nio.charset.Charset"};
        for (int i = 0; i < sec.length; i++) EXACT.add(sec[i]);
        String[] awt = {"Adjustable", "AlphaComposite", "AWTError", "AWTEvent", "AWTEventMulticaster", "AWTException", "BasicStroke", "BorderLayout", "CardLayout", "Color", "Component", "Component$BaselineResizeBehavior", "Composite", "CompositeContext",
            "Container", "Cursor", "Dimension", "EventQueue", "FlowLayout", "Font", "FontFormatException", "FontMetrics", "GradientPaint", "Graphics", "Graphics2D", "GraphicsConfiguration", "GraphicsDevice", "GraphicsEnvironment",
            "GridBagConstraints", "GridBagLayout", "GridLayout", "HeadlessException", "IllegalComponentStateException", "Image", "Insets", "ItemSelectable", "KeyboardFocusManager", "KeyEventDispatcher", "KeyEventPostProcessor", "LayoutManager", "LayoutManager2",
            "LinearGradientPaint", "MediaTracker", "MultipleGradientPaint", "Paint", "PaintContext", "Point", "Polygon", "RadialGradientPaint", "Rectangle", "RenderingHints", "RenderingHints$Key", "Shape", "Stroke", "TexturePaint", "Transparency", "Frame", "Window", "Panel", "Canvas", "AWTPermission", "GraphicsConfigTemplate"};
        for (int i = 0; i < awt.length; i++) EXACT.add("java.awt." + awt[i]);
    }

    /** The BD-J platform this runtime provides. */
    static boolean isPlatform(String name) {
        return name.startsWith("org.havi.") || name.startsWith("org.dvb.") || name.startsWith("org.davic.") || name.startsWith("org.bluray.")
            || name.startsWith("javax.tv.") || name.startsWith("javax.media.") || name.startsWith("javax.microedition.") || name.startsWith("witty.shim.");
    }

    /** A name a disc must not define itself. */
    static boolean isReserved(String name) {
        return name.startsWith("java.") || name.startsWith("javax.") || name.startsWith("sun.") || name.startsWith("jdk.") || name.startsWith("com.sun.") || name.startsWith("witty.");
    }

    /**
     * Whether a disc may not call this (names as in a class file, after renaming). Besides the methods above, that is
     * every method of the JDK's that takes or gives a class a disc may not link: Class.forName(Module, String) would
     * find any class, past DiscLoader. A disc's own class, or the platform's, may have inherited such a method, so
     * those are asked for too. Constructors are left alone: no call and no field gives a disc such an object, so
     * they get only null.
     */
    static boolean refusedCall(String owner, String name, String desc) {
        if (REFUSED.contains(name + desc)) return true;
        if (name.equals("<init>")) return false;
        String o = owner.replace('/', '.');
        if (o.startsWith("[") || !namesOther(desc)) return false; // an array has only Object's methods
        if (!isPlatform(o) && (isReserved(o) || allowedJdk(o))) return true;
        return inherited().contains(name + desc);
    }

    /** Whether a disc may not use this field: one of the JDK's, of a class a disc may not link. */
    static boolean refusedField(String owner, String desc) {
        String o = owner.replace('/', '.');
        return !isPlatform(o) && (isReserved(o) || allowedJdk(o)) && namesOther(desc);
    }

    /** Whether a descriptor names a class of the JDK's, or of ours, that a disc may not link. */
    private static boolean namesOther(String desc) {
        for (int at = desc.indexOf('L'); at >= 0; ) {
            int end = desc.indexOf(';', at);
            if (end < 0) return true;
            String c = desc.substring(at + 1, end).replace('/', '.');
            if (isReserved(c) && !isPlatform(c) && !allowedJdk(c)) return true;
            at = desc.indexOf('L', end);
        }
        return false;
    }

    private static Set<String> inherited;

    /**
     * The methods a class could inherit from those a disc may link that name a class it may not. Worked out when a
     * disc's class first makes such a call, which hardly any does.
     */
    private static synchronized Set<String> inherited() {
        if (inherited != null) return inherited;
        Set<String> all = new HashSet<String>();
        Set<String> from = new HashSet<String>(EXACT);
        // A disc's class that extends one of the replaced classes extends the replacement, and what that extends.
        for (String r : RENAME.values()) from.add(r.replace('/', '.'));
        for (String name : from) {
            try {
                for (Class<?> c = Class.forName(name, false, Sandbox.class.getClassLoader()); c != null; c = c.getSuperclass()) {
                    for (Method m : c.getDeclaredMethods()) {
                        String d = descriptor(m);
                        if (namesOther(d)) all.add(m.getName() + d);
                    }
                }
            } catch (ClassNotFoundException e) {
                // A Java without it has nothing to inherit from it.
            }
        }
        return inherited = all;
    }

    /** As a disc's class file names it, after renaming. */
    private static String descriptor(Method m) {
        StringBuilder s = new StringBuilder("(");
        for (Class<?> p : m.getParameterTypes()) s.append(descriptor(p));
        return s.append(')').append(descriptor(m.getReturnType())).toString();
    }

    private static String descriptor(Class<?> c) {
        if (c.isArray()) return "[" + descriptor(c.getComponentType());
        if (!c.isPrimitive()) {
            String n = c.getName().replace('.', '/');
            return "L" + (RENAME.containsKey(n) ? RENAME.get(n) : n) + ";";
        }
        return c == void.class ? "V" : c == boolean.class ? "Z" : c == byte.class ? "B" : c == char.class ? "C" : c == short.class ? "S"
            : c == int.class ? "I" : c == long.class ? "J" : c == float.class ? "F" : "D";
    }

    /** Whether a disc may have an object made of a class it holds: it can get the class of anything it is handed. */
    static boolean mayMake(Class<?> c) {
        String n = c.getName();
        return c.getClassLoader() instanceof DiscLoader || isPlatform(n) || allowedJdk(n);
    }

    static boolean allowedJdk(String name) {
        if (EXACT.contains(name)) return true;
        for (int i = 0; i < NOT_THESE.length; i++) if (name.startsWith(NOT_THESE[i])) return false;
        if (name.startsWith("java.lang.") && name.indexOf('.', 10) < 0 && (name.endsWith("Exception") || name.endsWith("Error"))) return true;
        for (int i = 0; i < PACKAGES.length; i++) if (name.startsWith(PACKAGES[i])) return true;
        return false;
    }
}
