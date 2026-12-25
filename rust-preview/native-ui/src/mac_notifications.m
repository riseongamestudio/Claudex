#import <AppKit/AppKit.h>
#import <UserNotifications/UserNotifications.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>
#include <stdlib.h>
#include <string.h>

// Process-owned delegate, no helper process, daemon or global preference edits.
@interface ClaudexNotificationDelegate : NSObject <UNUserNotificationCenterDelegate>
@property(nonatomic, strong) NSMutableArray<NSString *> *clicks;
@property(nonatomic, strong) NSMutableArray<UNNotificationRequest *> *pending;
@property(nonatomic) BOOL resolved;
@end

static ClaudexNotificationDelegate *delegate;

static void submit(UNNotificationRequest *request) {
    UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
    // Authorization can change in System Settings while this process stays alive.
    // A previous denial or scheduling failure must not disable later events.
    [center getNotificationSettingsWithCompletionHandler:^(UNNotificationSettings *settings) {
        if (settings.authorizationStatus != UNAuthorizationStatusAuthorized &&
            settings.authorizationStatus != UNAuthorizationStatusProvisional) {
            NSLog(@"Claudex notification skipped: permission is not authorized");
            return;
        }
        [center addNotificationRequest:request withCompletionHandler:^(NSError *error) {
            if (error) NSLog(@"Claudex notification scheduling failed: %@", error);
        }];
    }];
}

@implementation ClaudexNotificationDelegate
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions))completion {
    completion(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionSound);
}
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
 didReceiveNotificationResponse:(UNNotificationResponse *)response
         withCompletionHandler:(void (^)(void))completion {
    if ([response.actionIdentifier isEqualToString:UNNotificationDefaultActionIdentifier]) {
        @synchronized(self) {
            if (self.clicks.count >= 128) [self.clicks removeObjectAtIndex:0];
            // Delivery time is retained by Notification Center across app
            // restarts. Rust applies expiry and the saved opt-out cutoff before
            // presenting a window; no process-local token is required here.
            unsigned long long delivered = (unsigned long long)
                (response.notification.date.timeIntervalSince1970 * 1000.0);
            [self.clicks addObject:[NSString stringWithFormat:@"%llu:%@", delivered,
                response.notification.request.identifier]];
        }
        // The Rust UI owner resolves the target and presents its exact Slint
        // window. Activating NSApp here races that routing and can foreground
        // the floating monitor before the requested conversation is ready.
    }
    completion();
}
@end

int claudex_notifications_blocked(void) {
    @autoreleasepool {
        if (![NSBundle mainBundle].bundleIdentifier.length) return 0;
        __block int blocked = 0;
        dispatch_semaphore_t answered = dispatch_semaphore_create(0);
        [[UNUserNotificationCenter currentNotificationCenter]
            getNotificationSettingsWithCompletionHandler:^(UNNotificationSettings *settings) {
                blocked = settings.authorizationStatus != UNAuthorizationStatusAuthorized &&
                          settings.authorizationStatus != UNAuthorizationStatusProvisional;
                dispatch_semaphore_signal(answered);
            }];
        if (dispatch_semaphore_wait(answered, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC)))
            return 0;
        return blocked;
    }
}

char *claudex_notifications_install(void) {
    @autoreleasepool {
        if (![NSBundle mainBundle].bundleIdentifier.length)
            return strdup("macOS notifications require a packaged .app with bundle identifier");
        @synchronized([ClaudexNotificationDelegate class]) {
            if (delegate) return NULL;
            delegate = [ClaudexNotificationDelegate new];
            delegate.clicks = [NSMutableArray new];
            delegate.pending = [NSMutableArray new];
            UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
            center.delegate = delegate;
            [center requestAuthorizationWithOptions:(UNAuthorizationOptionAlert | UNAuthorizationOptionSound)
                completionHandler:^(BOOL granted, NSError *error) {
                    NSArray *requests;
                    @synchronized(delegate) {
                        delegate.resolved = YES;
                        requests = [delegate.pending copy];
                        [delegate.pending removeAllObjects];
                    }
                    if (error) NSLog(@"Claudex notification authorization failed: %@", error);
                    if (granted) for (UNNotificationRequest *request in requests) submit(request);
                }];
        }
        return NULL;
    }
}

// The shared Rust notification model supplies a sanitized preview. Keep a
// defensive native ceiling too, without cutting Vietnamese combining marks or
// emoji sequences. This helper only creates content; it never asks permission,
// submits a notification, or plays a sound.
static NSString *notificationText(const char *value, NSUInteger limit) {
    NSString *text = value ? [NSString stringWithUTF8String:value] : nil;
    if (!text) return @"";
    NSMutableString *clean = [NSMutableString new];
    NSCharacterSet *controls = NSCharacterSet.controlCharacterSet;
    NSCharacterSet *whitespace = NSCharacterSet.whitespaceAndNewlineCharacterSet;
    BOOL space = NO;
    for (NSUInteger index = 0; index < text.length; index++) {
        unichar character = [text characterAtIndex:index];
        // Direction overrides/isolates and invisible formatting must not make
        // a preview impersonate another title or notification kind.
        if ((character >= 0x202A && character <= 0x202E) ||
            (character >= 0x2066 && character <= 0x2069) ||
            character == 0x200B || character == 0x200E || character == 0x200F ||
            character == 0xFEFF) continue;
        if (([controls characterIsMember:character] && character != 0x200C && character != 0x200D) ||
            [whitespace characterIsMember:character]) {
            space = clean.length > 0;
            continue;
        }
        if (space) [clean appendString:@" "];
        space = NO;
        [clean appendFormat:@"%C", character];
    }
    __block NSUInteger count = 0;
    __block NSUInteger end = clean.length;
    __block NSUInteger ellipsisStart = 0;
    [clean enumerateSubstringsInRange:NSMakeRange(0, clean.length)
        options:NSStringEnumerationByComposedCharacterSequences
        usingBlock:^(NSString *substring, NSRange range, NSRange enclosingRange, BOOL *stop) {
            if (count + 1 == limit) ellipsisStart = range.location;
            if (count++ == limit) { end = ellipsisStart; *stop = YES; }
        }];
    return end < clean.length ? [[clean substringToIndex:end] stringByAppendingString:@"…"] : clean;
}

static UNMutableNotificationContent *notificationContent(const char *title, const char *body,
                                                         bool question) {
    UNMutableNotificationContent *content = [UNMutableNotificationContent new];
    content.title = notificationText(title, 120);
    if (!content.title.length) content.title = @"Claudex";
    content.subtitle = question ? @"Cần phản hồi" : @"Đã hoàn thành";
    content.body = notificationText(body, 240);
    if (!content.body.length)
        content.body = question ? @"Cần bạn phản hồi." : @"Tác vụ đã hoàn thành.";
    NSString *name = question ? @"ClaudexQuestion.aiff" : @"ClaudexComplete.aiff";
    content.sound = [UNNotificationSound soundNamed:name];
    return content;
}

char *claudex_notifications_notify(const char *identifier, const char *title,
                                  const char *body, bool question, bool silent) {
    @autoreleasepool {
        if (!delegate) return strdup("macOS notification bridge is not installed");
        NSString *name = question ? @"ClaudexQuestion" : @"ClaudexComplete";
        if (![[NSBundle mainBundle] pathForResource:name ofType:@"aiff"])
            return strdup("Packaged notification sound is missing");
        UNMutableNotificationContent *content = notificationContent(title, body, question);
        if (silent) content.sound = nil;
        UNNotificationRequest *request = [UNNotificationRequest
            requestWithIdentifier:[NSString stringWithUTF8String:identifier] content:content trigger:nil];
        @synchronized(delegate) {
            if (!delegate.resolved) {
                // A stable event ID replaces queued duplicates while permission is pending.
                NSIndexSet *duplicates = [delegate.pending indexesOfObjectsPassingTest:
                    ^BOOL(UNNotificationRequest *old, NSUInteger index, BOOL *stop) {
                        return [old.identifier isEqualToString:request.identifier];
                    }];
                [delegate.pending removeObjectsAtIndexes:duplicates];
                if (delegate.pending.count >= 128) return strdup("Notification authorization queue is full");
                [delegate.pending addObject:request];
                return NULL;
            }
        }
        submit(request);
        return NULL;
    }
}

char *claudex_notifications_poll_click(void) {
    @autoreleasepool {
        if (!delegate) return NULL;
        @synchronized(delegate) {
            if (!delegate.clicks.count) return NULL;
            NSString *value = delegate.clicks.firstObject;
            char *result = strdup(value.UTF8String);
            [delegate.clicks removeObjectAtIndex:0];
            return result;
        }
    }
}

void claudex_notifications_free(char *value) { free(value); }

// Called only after an explicit tray/notification activation and after Slint
// has shown its window. Activating NSApp alone does not make the intended
// window key (in particular when the app also owns the floating monitor).
// Clicking the Dock icon or opening the app again while it runs hidden. winit
// owns the application delegate and has no such method, so add only this one.
static BOOL reopenRequested;
static BOOL handleReopen(id self, SEL command, NSApplication *app, BOOL visible) {
    reopenRequested = YES;
    return NO;
}
int claudex_take_reopen(void) {
    BOOL requested = reopenRequested;
    reopenRequested = NO;
    return requested;
}

static NSColor *panelColor(const double rgb[3]) {
    return [NSColor colorWithSRGBRed:rgb[0] green:rgb[1] blue:rgb[2] alpha:1];
}

// `rgb` is Theme.panel, dark then light: the native title bar continues the
// app and follows the system with it.
void claudex_shell_install(const double rgb[6]) {
    if (![NSThread isMainThread]) return;
    [NSApplication sharedApplication];
    id<NSApplicationDelegate> owner = NSApp.delegate;
    SEL reopen = @selector(applicationShouldHandleReopen:hasVisibleWindows:);
    if (owner && class_addMethod(object_getClass(owner), reopen, (IMP)handleReopen, "c@:@c")) {
        // AppKit remembers which methods a delegate answers when it is set.
        NSApp.delegate = nil;
        NSApp.delegate = owner;
    }
    static id observer;
    if (observer) return;
    NSColor *dark = panelColor(rgb), *light = panelColor(rgb + 3);
    NSColor *panel = [NSColor colorWithName:nil dynamicProvider:^NSColor *(NSAppearance *look) {
        NSString *match = [look bestMatchFromAppearancesWithNames:
            @[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]];
        return [match isEqualToString:NSAppearanceNameDarkAqua] ? dark : light;
    }];
    observer = [[NSNotificationCenter defaultCenter]
        addObserverForName:NSWindowDidBecomeKeyNotification object:nil queue:nil
                usingBlock:^(NSNotification *note) {
        NSWindow *window = note.object;
        // Only the chat window; the frameless monitor keeps its own material.
        if (![window.title isEqualToString:@"Claudex"] ||
            !(window.styleMask & NSWindowStyleMaskTitled)) return;
        window.titlebarAppearsTransparent = YES;
        window.backgroundColor = panel;
    }];
}

int claudex_present_window(void *viewPtr) {
    if (![NSThread isMainThread] || !viewPtr) return 0;
    NSWindow *window = [(__bridge NSView *)viewPtr window];
    if (!window) return 0;
    [NSApp unhide:nil];
    if (window.isMiniaturized) [window deminiaturize:nil];
    [window makeKeyAndOrderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];
    return 1;
}

// Marked as it is made, see `main.rs`: a chat head and what goes with it.
static BOOL quiet(NSWindow *window) {
    return [window.tabbingIdentifier isEqualToString:@"claudex.quiet"];
}
static BOOL (*could_be_key)(id, SEL);
static BOOL can_be_key(id window, SEL name) {
    return !quiet(window) && could_be_key(window, name);
}
static BOOL (*could_be_main)(id, SEL);
static BOOL can_be_main(id window, SEL name) {
    return !quiet(window) && could_be_main(window, name);
}
static void (*make_key)(id, SEL, id);
// winit shows every window by giving it the keyboard. A quiet one took it from
// the small chat window, which then closed; and as it was hidden AppKit handed
// the keyboard on to another head and laid that on top. Nor may it be the main
// window: AppKit takes the topmost for that as the chat window goes, and lays it
// under all the others.
static void make_key_unless_quiet(id window, SEL name, id sender) {
    if (!quiet(window)) { make_key(window, name, sender); return; }
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        // winit answers for its own class, which exists only by now.
        Method method = class_getInstanceMethod(object_getClass(window), @selector(canBecomeKeyWindow));
        could_be_key = (BOOL (*)(id, SEL))method_setImplementation(method, (IMP)can_be_key);
        method = class_getInstanceMethod(object_getClass(window), @selector(canBecomeMainWindow));
        could_be_main = (BOOL (*)(id, SEL))method_setImplementation(method, (IMP)can_be_main);
    });
    // winit asks for tabs where a window carries such a mark.
    ((NSWindow *)window).tabbingMode = NSWindowTabbingModeDisallowed;
    [window orderFrontRegardless];
}
__attribute__((constructor)) static void keep_quiet_windows_quiet(void) {
    Method method = class_getInstanceMethod(NSWindow.class, @selector(makeKeyAndOrderFront:));
    make_key = (void (*)(id, SEL, id))method_setImplementation(method, (IMP)make_key_unless_quiet);
}

void claudex_float_window(void *viewPtr, double corner) {
    if (![NSThread isMainThread] || !viewPtr) return;
    NSView *view = (__bridge NSView *)viewPtr;
    NSWindow *window = view.window;
    if (!window) return;
    if (corner < 0) { [window orderOut:nil]; return; }
    if (corner == 0) {
        // Over the small window, whichever was clicked last.
        window.level = NSFloatingWindowLevel + 1;
        [window orderFrontRegardless];
    }
    window.collectionBehavior |= NSWindowCollectionBehaviorCanJoinAllSpaces
        | NSWindowCollectionBehaviorFullScreenAuxiliary;
    if (corner <= 0) { window.hasShadow = NO; return; }
    window.opaque = NO;
    window.backgroundColor = NSColor.clearColor;
    NSView *content = window.contentView;
    content.wantsLayer = YES;
    content.layer.cornerRadius = corner;
    content.layer.masksToBounds = YES;
    window.hasShadow = YES;
    [window invalidateShadow];
}

// On top of its level where there is none to lie under.
void claudex_lay_under(void *viewPtr, void *overPtr) {
    if (![NSThread isMainThread] || !viewPtr) return;
    NSWindow *window = ((__bridge NSView *)viewPtr).window;
    // Over the small window, whichever was clicked last.
    window.level = NSFloatingWindowLevel + 1;
    NSWindow *over = overPtr ? ((__bridge NSView *)overPtr).window : nil;
    if (over) [window orderWindow:NSWindowBelow relativeTo:over.windowNumber];
    else [window orderFrontRegardless];
}

void claudex_scale_window(void *viewPtr, double scale, double x, double y, double alpha) {
    if (![NSThread isMainThread] || !viewPtr) return;
    NSWindow *window = ((__bridge NSView *)viewPtr).window;
    NSView *content = window.contentView;
    if (!content) return;
    window.alphaValue = alpha;
    content.wantsLayer = YES;
    CALayer *layer = content.layer;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    if (scale >= 1) {
        layer.affineTransform = CGAffineTransformIdentity;
    } else {
        // The point comes in pixels from the top; a layer counts in points,
        // from its anchor, and upwards unless its view is flipped.
        double dots = window.backingScaleFactor;
        CGSize size = content.bounds.size;
        double left = x / dots - layer.anchorPoint.x * size.width;
        double up = y / dots;
        if (!layer.superlayer.contentsAreFlipped) up = size.height - up;
        up -= layer.anchorPoint.y * size.height;
        CGAffineTransform move = CGAffineTransformMakeTranslation(left * (1 - scale), up * (1 - scale));
        layer.affineTransform = CGAffineTransformScale(move, scale, scale);
    }
    [CATransaction commit];
}

void claudex_pointer(double *x, double *y) {
    NSPoint at = NSEvent.mouseLocation;
    *x = at.x;
    *y = NSMaxY(NSScreen.screens.firstObject.frame) - at.y;
}

void claudex_chime(void) {
    NSSound *sound = [NSSound soundNamed:@"ClaudexComplete"];
    [sound stop];
    [sound play];
}

// This state belongs to the window, not to the optional material backdrop:
// turning blur off must not leave a focus shadow behind. Never change the
// style mask or frame here, so Slint's no-frame and monitor geometry survive.
@interface ClaudexMonitorFocus : NSObject
@property(nonatomic, weak) NSWindow *window;
@property(nonatomic, strong) NSMutableArray *observers;
- (void)applyActive:(BOOL)active;
- (void)detach;
@end

static char monitorFocusKey;

@implementation ClaudexMonitorFocus
- (void)applyActive:(BOOL)active {
    NSWindow *window = self.window;
    if (window) window.hasShadow = active && !window.ignoresMouseEvents;
}
- (void)detach {
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    for (id observer in self.observers) [center removeObserver:observer];
    [self.observers removeAllObjects];
    self.window = nil;
}
- (void)dealloc { [self detach]; }
@end

// Slint provides a borrowed NSView on the main UI thread. Window-specific
// observers react to actual key changes; no focus polling or window raising.
int claudex_monitor_input(void *viewPtr, int enabled) {
    if (![NSThread isMainThread] || !viewPtr) return 0;
    NSWindow *window = [(__bridge NSView *)viewPtr window];
    if (!window) return 0;
    window.ignoresMouseEvents = !enabled;
    ClaudexMonitorFocus *state = objc_getAssociatedObject(window, &monitorFocusKey);
    if (!state) {
        state = [ClaudexMonitorFocus new];
        state.window = window;
        state.observers = [NSMutableArray new];
        objc_setAssociatedObject(window, &monitorFocusKey, state, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        __weak ClaudexMonitorFocus *weakState = state;
        NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
        [state.observers addObject:[center addObserverForName:NSWindowDidBecomeKeyNotification
            object:window queue:nil usingBlock:^(NSNotification *notification) {
                [weakState applyActive:NSApp.isActive];
            }]];
        [state.observers addObject:[center addObserverForName:NSWindowDidResignKeyNotification
            object:window queue:nil usingBlock:^(NSNotification *notification) {
                [weakState applyActive:NO];
            }]];
        // App deactivation can precede the window's resign-key notification.
        [state.observers addObject:[center addObserverForName:NSApplicationDidResignActiveNotification
            object:NSApp queue:nil usingBlock:^(NSNotification *notification) {
                [weakState applyActive:NO];
            }]];
        [state.observers addObject:[center addObserverForName:NSApplicationDidBecomeActiveNotification
            object:NSApp queue:nil usingBlock:^(NSNotification *notification) {
                ClaudexMonitorFocus *current = weakState;
                [current applyActive:current.window.isKeyWindow];
            }]];
        [state.observers addObject:[center addObserverForName:NSWindowWillCloseNotification
            object:window queue:nil usingBlock:^(NSNotification *notification) {
                ClaudexMonitorFocus *current = weakState;
                NSWindow *closedWindow = current.window;
                [current detach];
                if (closedWindow) objc_setAssociatedObject(closedWindow, &monitorFocusKey,
                    nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
            }]];
    }
    [state applyActive:window.isKeyWindow && NSApp.isActive];
    window.level = NSFloatingWindowLevel;
    return window.ignoresMouseEvents == !enabled;
}

// Keep winit's NSView as NSWindow.contentView: winit expects its own view there
// for input and resizing. The material is a sibling immediately behind it,
// never a child composited over Slint's controls. Only the Stats Monitor uses
// this bridge; it does not change NSView classes or global window defaults.
@interface ClaudexMonitorBackdrop : NSObject
@property(nonatomic, weak) NSWindow *window;
@property(nonatomic, weak) NSView *foreground;
@property(nonatomic, strong) NSVisualEffectView *effect;
@property(nonatomic, strong) NSColor *originalBackground;
@property(nonatomic) BOOL originalOpaque;
@property(nonatomic, weak) CALayer *surfaceLayer;
@property(nonatomic) BOOL originalLayerOpaque;
@property(nonatomic) BOOL originalFrameNotifications;
@property(nonatomic, strong) id frameObserver;
@property(nonatomic, strong) id closeObserver;
- (void)detach;
@end

static char monitorBackdropKey;
static __weak ClaudexMonitorBackdrop *monitorBackdrop;

@implementation ClaudexMonitorBackdrop
- (void)detach {
    NSNotificationCenter *center = [NSNotificationCenter defaultCenter];
    if (self.frameObserver) [center removeObserver:self.frameObserver];
    if (self.closeObserver) [center removeObserver:self.closeObserver];
    self.frameObserver = nil;
    self.closeObserver = nil;
    [self.effect removeFromSuperview];
    self.effect = nil;
    NSWindow *window = self.window;
    if (window) {
        window.opaque = self.originalOpaque;
        window.backgroundColor = self.originalBackground;
    }
    CALayer *layer = self.surfaceLayer;
    if (layer) layer.opaque = self.originalLayerOpaque;
    NSView *foreground = self.foreground;
    if (foreground) foreground.postsFrameChangedNotifications = self.originalFrameNotifications;
    self.window = nil;
    self.foreground = nil;
    self.surfaceLayer = nil;
}
- (void)dealloc {
    [self detach];
}
@end

// Called on hide/disable and before replacing a recreated native window. A
// weak process slot never keeps a closed NSWindow alive; its associated state
// is released on close/deallocation even if Rust cannot obtain its old handle.
void claudex_monitor_backdrop_clear(void) {
    if (![NSThread isMainThread]) return;
    ClaudexMonitorBackdrop *state = monitorBackdrop;
    NSWindow *window = state.window;
    [state detach];
    if (window) objc_setAssociatedObject(window, &monitorBackdropKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    monitorBackdrop = nil;
}

int claudex_monitor_backdrop(void *viewPtr) {
    if (![NSThread isMainThread]) return -1;
    if (!viewPtr) return -2;
    NSView *view = (__bridge NSView *)viewPtr;
    NSWindow *window = view.window;
    if (!window) return -2;
    NSView *parent = view.superview;
    if (!parent) return -3;
    if ([NSWorkspace sharedWorkspace].accessibilityDisplayShouldReduceTransparency) return -4;
    // Do not report material success through an opaque winit surface. Rust's
    // window creation and Slint background must both opt into transparency.
    if (view.isOpaque) return -5;

    ClaudexMonitorBackdrop *state = monitorBackdrop;
    if (state && (state.window != window || state.foreground != view || state.effect.superview != parent)) {
        claudex_monitor_backdrop_clear();
        state = nil;
    }
    if (!state) {
        state = [ClaudexMonitorBackdrop new];
        state.window = window;
        state.foreground = view;
        state.originalOpaque = window.isOpaque;
        state.originalBackground = window.backgroundColor;
        state.surfaceLayer = view.layer;
        state.originalLayerOpaque = view.layer.isOpaque;
        state.originalFrameNotifications = view.postsFrameChangedNotifications;
        NSVisualEffectView *effect = [[NSVisualEffectView alloc] initWithFrame:view.frame];
        effect.wantsLayer = YES;
        effect.layer.cornerRadius = 12.0;
        effect.layer.masksToBounds = YES;
        effect.material = NSVisualEffectMaterialHUDWindow;
        effect.blendingMode = NSVisualEffectBlendingModeBehindWindow;
        effect.state = NSVisualEffectStateActive;
        // Stats keeps its light ink on dark glass in either system theme.
        effect.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
        effect.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        state.effect = effect;
        [parent addSubview:effect positioned:NSWindowBelow relativeTo:view];
        objc_setAssociatedObject(window, &monitorBackdropKey, state, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        monitorBackdrop = state;

        __weak ClaudexMonitorBackdrop *weakState = state;
        NSNotificationCenter *center = [NSNotificationCenter defaultCenter];
        view.postsFrameChangedNotifications = YES;
        state.frameObserver = [center addObserverForName:NSViewFrameDidChangeNotification
            object:view queue:nil usingBlock:^(NSNotification *notification) {
                ClaudexMonitorBackdrop *current = weakState;
                current.effect.frame = current.foreground.frame;
            }];
        state.closeObserver = [center addObserverForName:NSWindowWillCloseNotification
            object:window queue:nil usingBlock:^(NSNotification *notification) {
                ClaudexMonitorBackdrop *current = weakState;
                NSWindow *closedWindow = current.window;
                [current detach];
                if (closedWindow) objc_setAssociatedObject(closedWindow, &monitorBackdropKey,
                    nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
                if (monitorBackdrop == current) monitorBackdrop = nil;
            }];
    }
    window.opaque = NO;
    window.backgroundColor = NSColor.clearColor;
    // A renderer may replace its backing layer after a resize or re-show.
    // Restore only layers whose opacity this bridge actually changed.
    if (state.surfaceLayer != view.layer) {
        state.surfaceLayer.opaque = state.originalLayerOpaque;
        state.surfaceLayer = view.layer;
        state.originalLayerOpaque = view.layer.isOpaque;
    }
    view.layer.opaque = NO;
    state.effect.frame = view.frame;
    return 1;
}

#import <ImageIO/ImageIO.h>

// Paths of the files that were copied, one a line, for an explicit paste.
char *claudex_clipboard_files(void) {
    if (!NSThread.isMainThread) return NULL;
    @autoreleasepool {
        NSArray *urls = [NSPasteboard.generalPasteboard readObjectsForClasses:@[NSURL.class]
            options:@{NSPasteboardURLReadingFileURLsOnlyKey: @YES}];
        NSMutableArray *paths = [NSMutableArray array];
        for (NSURL *url in urls)
            if (url.path && ![url.path containsString:@"\n"] && paths.count < 64)
                [paths addObject:url.path];
        return paths.count ? strdup([paths componentsJoinedByString:@"\n"].fileSystemRepresentation) : NULL;
    }
}

// Explicit paste only. This function never registers clipboard observers,
// changes pasteboard contents, reads file URLs, or activates any application.
// malloc-owned outputs are released by claudex_notifications_free in Rust.
int claudex_clipboard_image_png(unsigned char **output, size_t *length, char **error) {
    if (!output || !length || !error) return -1;
    *output = NULL;
    *length = 0;
    *error = NULL;
    @autoreleasepool {
        int (^fail)(NSString *) = ^int(NSString *message) {
            *error = strdup(message.UTF8String);
            return -1;
        };
        if (![NSThread isMainThread])
            return fail(@"Image paste must run on the macOS UI thread");
        CGImageSourceRef source = NULL;
        CGImageRef image = NULL;
        @try {
            const NSUInteger maxBytes = 256ULL * 1024ULL * 1024ULL;
            const unsigned long long maxEdge = 16384;
            // A conservative pixel cap bounds even 16-bit RGBA decoding to
            // 128 MiB, leaving headroom for native conversion/PNG encoding.
            const unsigned long long maxPixels = 16ULL * 1024ULL * 1024ULL;
            NSPasteboard *pasteboard = NSPasteboard.generalPasteboard;
            NSInteger changeCount = pasteboard.changeCount;
            NSPasteboardType type = [pasteboard availableTypeFromArray:
                @[NSPasteboardTypePNG, NSPasteboardTypeTIFF]];
            if (!type) return 0;
            NSData *data = [pasteboard dataForType:type];
            if (pasteboard.changeCount != changeCount)
                return fail(@"Clipboard changed during paste; please paste again");
            if (!data.length || data.length > maxBytes)
                return fail(@"Clipboard image is empty or exceeds 256 MiB");
            source = CGImageSourceCreateWithData((__bridge CFDataRef)data,
                (__bridge CFDictionaryRef)@{(id)kCGImageSourceShouldCache: @NO});
            if (!source || CGImageSourceGetCount(source) == 0)
                return fail(@"Clipboard PNG/TIFF image could not be read");
            NSString *sourceType = (__bridge NSString *)CGImageSourceGetType(source);
            if (![sourceType isEqualToString:@"public.png"] &&
                ![sourceType isEqualToString:@"public.tiff"])
                return fail(@"Clipboard image is not a PNG or TIFF");
            NSDictionary *properties = CFBridgingRelease(
                CGImageSourceCopyPropertiesAtIndex(source, 0, NULL));
            unsigned long long width = [properties[(id)kCGImagePropertyPixelWidth] unsignedLongLongValue];
            unsigned long long height = [properties[(id)kCGImagePropertyPixelHeight] unsignedLongLongValue];
            unsigned long long depth = [properties[(id)kCGImagePropertyDepth] unsignedLongLongValue];
            if (!width || !height || width > maxEdge || height > maxEdge ||
                width * height > maxPixels || depth > 16)
                return fail(@"Clipboard image dimensions or bit depth exceed paste limits");
            // Metadata was checked before asking ImageIO to decompress pixels.
            image = CGImageSourceCreateImageAtIndex(source, 0, (__bridge CFDictionaryRef)@{
                (id)kCGImageSourceShouldCache: @NO,
                (id)kCGImageSourceShouldAllowFloat: @NO
            });
            if (!image) return fail(@"Clipboard PNG/TIFF image could not be decoded");
            size_t decodedHeight = CGImageGetHeight(image);
            size_t rowBytes = CGImageGetBytesPerRow(image);
            if (CGImageGetWidth(image) != width || decodedHeight != height ||
                rowBytes == 0 || rowBytes > maxBytes / decodedHeight)
                return fail(@"Decoded clipboard image exceeds paste limits");
            NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithCGImage:image];
            NSData *png = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
            if (!png.length || png.length > maxBytes)
                return fail(@"Encoded clipboard image is empty or exceeds 256 MiB");
            unsigned char *copy = malloc(png.length);
            if (!copy) return fail(@"Not enough memory to paste image");
            memcpy(copy, png.bytes, png.length);
            *output = copy;
            *length = png.length;
            return 1;
        } @catch (NSException *exception) {
            return fail(@"macOS could not read the clipboard image");
        } @finally {
            if (image) CGImageRelease(image);
            if (source) CFRelease(source);
        }
    }
}

// End the input method's composition without inserting it: the caller has
// already placed the word in the focused field.
void claudex_discard_composition(void *view) {
    id<NSTextInputClient> client = (__bridge id)view;
    if (NSThread.isMainThread && [client conformsToProtocol:@protocol(NSTextInputClient)] &&
        [client hasMarkedText])
        [client unmarkText];
}

// Apple's Vietnamese input method ends a word with three calls in one key press:
// insertText(word), setMarkedText(""), insertText(" "). Winit only takes text
// while something is marked and then treats the key as used by the input method,
// so the space, comma or digit after every word vanished. Mark that trailing
// text first; winit then commits it like the word before it.
static IMP claudex_key_down, claudex_insert_text;
static __unsafe_unretained id claudex_composing_view;

static void claudex_view_key_down(id self, SEL command, NSEvent *event) {
    id previous = claudex_composing_view;
    claudex_composing_view = [self hasMarkedText] ? self : nil;
    ((void (*)(id, SEL, NSEvent *))claudex_key_down)(self, command, event);
    claudex_composing_view = previous;
}

static void claudex_view_insert_text(id self, SEL command, id value, NSRange range) {
    NSString *text = [value isKindOfClass:NSAttributedString.class] ? [value string] : value;
    if (claudex_composing_view == self && text.length && ![self hasMarkedText] &&
        ![NSCharacterSet.controlCharacterSet characterIsMember:[text characterAtIndex:0]])
        [self setMarkedText:text
              selectedRange:NSMakeRange(text.length, 0)
           replacementRange:NSMakeRange(NSNotFound, 0)];
    ((void (*)(id, SEL, id, NSRange))claudex_insert_text)(self, command, value, range);
}

// Every window shares winit's view class, so one call covers all text fields.
void claudex_keep_text_after_word(void *view) {
    if (claudex_key_down || !NSThread.isMainThread) return;
    Class type = object_getClass((__bridge id)view);
    SEL key = @selector(keyDown:), insert = @selector(insertText:replacementRange:);
    Method on_key = class_getInstanceMethod(type, key);
    Method on_insert = class_getInstanceMethod(type, insert);
    if (!on_key || !on_insert) return;
    claudex_key_down = method_getImplementation(on_key);
    claudex_insert_text = method_getImplementation(on_insert);
    class_replaceMethod(type, key, (IMP)claudex_view_key_down, method_getTypeEncoding(on_key));
    class_replaceMethod(type, insert, (IMP)claudex_view_insert_text,
                        method_getTypeEncoding(on_insert));
}
