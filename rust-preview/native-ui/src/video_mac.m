// Native AVFoundation decoder/player. No view, window or browser is created.
// All public entrypoints are main-thread-only. ARC owns async completion state.
#import <AVFoundation/AVFoundation.h>
#import <CoreImage/CoreImage.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#include <math.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    uint8_t *pixels;
    size_t length;
    uint32_t width;
    uint32_t height;
    double position;
    double duration;
    int playing;
    int ended;
} ClaudexVideoUpdate;

@interface ClaudexVideoPlayer : NSObject
@property(nonatomic, strong) AVPlayer *player;
@property(nonatomic, strong) AVPlayerItem *item;
@property(nonatomic, strong) AVPlayerItemVideoOutput *output;
@property(nonatomic, strong) AVAssetImageGenerator *generator;
@property(nonatomic, strong) CIContext *context;
@property(nonatomic, strong) NSData *poster;
@property(nonatomic, strong) NSString *failure;
@property(nonatomic) uint32_t posterWidth;
@property(nonatomic) uint32_t posterHeight;
@property(nonatomic) CGAffineTransform transform;
@property(nonatomic) BOOL metadataReady;
@property(nonatomic) BOOL needsPoster;
@property(nonatomic) BOOL posterPending;
@property(nonatomic) BOOL seeking;
@property(nonatomic) BOOL closed;
@property(nonatomic) NSUInteger generation;
@end
@implementation ClaudexVideoPlayer
@end

static int fail(char **error, NSString *message) {
    if (error) *error = strdup((message ?: @"AVFoundation failed").UTF8String);
    return 0;
}

static ClaudexVideoPlayer *checked(void *handle, char **error) {
    if (!pthread_main_np()) {
        fail(error, @"Video player must be used on the macOS main thread");
        return nil;
    }
    ClaudexVideoPlayer *state = (__bridge ClaudexVideoPlayer *)handle;
    if (!state || state.closed) {
        fail(error, @"Video player is closed");
        return nil;
    }
    return state;
}

// CGImage pixels already have their top row first when drawn into a bitmap
// context. Do not apply a view-style Y flip: it would invert the pixel rows.
// Explicit RGBA byte order is independent of CPU endianness.
static NSData *rgba_image(CGImageRef image, uint32_t *width, uint32_t *height) {
    size_t originalWidth = CGImageGetWidth(image), originalHeight = CGImageGetHeight(image);
    if (!originalWidth || !originalHeight) return nil;
    double scale = fmin(1.0, 1280.0 / fmax(originalWidth, originalHeight));
    size_t w = MAX(1, (size_t)llround(originalWidth * scale));
    size_t h = MAX(1, (size_t)llround(originalHeight * scale));
    NSMutableData *bytes = [NSMutableData dataWithLength:w * h * 4];
    CGColorSpaceRef colors = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef bitmap = CGBitmapContextCreate(bytes.mutableBytes, w, h, 8, w * 4,
        colors, kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(colors);
    if (!bitmap) return nil;
    CGContextSetBlendMode(bitmap, kCGBlendModeCopy);
    CGContextSetInterpolationQuality(bitmap, kCGInterpolationMedium);
    CGContextDrawImage(bitmap, CGRectMake(0, 0, w, h), image);
    CGContextRelease(bitmap);
    // Video is opaque. Explicitly unpremultiply if a codec supplies alpha so
    // Slint SharedPixelBuffer<Rgba8Pixel> receives straight RGBA consistently.
    uint8_t *p = bytes.mutableBytes;
    for (size_t i = 0; i < w * h; ++i, p += 4) {
        unsigned alpha = p[3];
        if (alpha && alpha != 255) {
            p[0] = MIN(255u, (p[0] * 255u + alpha / 2) / alpha);
            p[1] = MIN(255u, (p[1] * 255u + alpha / 2) / alpha);
            p[2] = MIN(255u, (p[2] * 255u + alpha / 2) / alpha);
        }
    }
    *width = (uint32_t)w;
    *height = (uint32_t)h;
    return bytes;
}

static void request_poster(ClaudexVideoPlayer *state) {
    if (!state.needsPoster || state.posterPending || state.seeking) return;
    state.posterPending = YES;
    state.needsPoster = NO;
    NSUInteger generation = state.generation;
    CMTime time = state.player.currentTime;
    if (!CMTIME_IS_NUMERIC(time) || CMTimeGetSeconds(time) < 0) time = kCMTimeZero;
    double duration = CMTimeGetSeconds(state.item.duration);
    // A timestamp at the exact end has no decoded image.
    if (isfinite(duration) && duration > 0 && CMTimeGetSeconds(time) >= duration) {
        time = CMTimeMakeWithSeconds(fmax(0, duration - 1.0 / 30.0), 600);
    }
    __weak ClaudexVideoPlayer *weakState = state;
    [state.generator generateCGImagesAsynchronouslyForTimes:@[[NSValue valueWithCMTime:time]]
        completionHandler:^(CMTime requested, CGImageRef image, CMTime actual,
                            AVAssetImageGeneratorResult result, NSError *error) {
            (void)requested; (void)actual;
            uint32_t width = 0, height = 0;
            NSData *bytes = result == AVAssetImageGeneratorSucceeded && image
                ? rgba_image(image, &width, &height) : nil;
            NSString *failure = result == AVAssetImageGeneratorFailed
                ? (error.localizedDescription ?: @"Could not decode video poster") : nil;
            dispatch_async(dispatch_get_main_queue(), ^{
                ClaudexVideoPlayer *live = weakState;
                if (!live || live.closed || live.generation != generation) return;
                live.posterPending = NO;
                if (bytes) {
                    live.poster = bytes;
                    live.posterWidth = width;
                    live.posterHeight = height;
                } else if (failure) {
                    live.failure = failure;
                }
            });
        }];
}

void *claudex_video_mac_open(const char *path, char **error) {
    @autoreleasepool {
        if (!pthread_main_np()) {
            fail(error, @"Video player must be opened on the macOS main thread");
            return NULL;
        }
        NSString *name = path ? [NSString stringWithUTF8String:path] : nil;
        BOOL directory = NO;
        if (!name.isAbsolutePath || ![[NSFileManager defaultManager] fileExistsAtPath:name isDirectory:&directory] || directory) {
            fail(error, @"Video path must be an existing absolute local file");
            return NULL;
        }
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:name]
            options:@{AVURLAssetPreferPreciseDurationAndTimingKey:@YES}];
        ClaudexVideoPlayer *state = [ClaudexVideoPlayer new];
        state.item = [AVPlayerItem playerItemWithAsset:asset];
        state.output = [[AVPlayerItemVideoOutput alloc] initWithPixelBufferAttributes:@{
            (NSString *)kCVPixelBufferPixelFormatTypeKey:@(kCVPixelFormatType_32BGRA)}];
        [state.item addOutput:state.output];
        state.player = [AVPlayer playerWithPlayerItem:state.item];
        state.player.actionAtItemEnd = AVPlayerActionAtItemEndPause;
        state.player.volume = 1.0f;
        state.context = [CIContext contextWithOptions:@{kCIContextCacheIntermediates:@NO}];
        state.generator = [[AVAssetImageGenerator alloc] initWithAsset:asset];
        state.generator.appliesPreferredTrackTransform = YES;
        state.generator.maximumSize = CGSizeMake(1280, 1280);
        state.generator.requestedTimeToleranceBefore = kCMTimeZero;
        state.generator.requestedTimeToleranceAfter = CMTimeMake(1, 30);
        state.transform = CGAffineTransformIdentity;
        state.needsPoster = YES;
        return (void *)CFBridgingRetain(state);
    }
}

int claudex_video_mac_poll(void *handle, ClaudexVideoUpdate *update, char **error) {
    @autoreleasepool {
        if (!update) return fail(error, @"Missing video update");
        memset(update, 0, sizeof(*update));
        ClaudexVideoPlayer *state = checked(handle, error);
        if (!state) return 0;
        if (state.item.status == AVPlayerItemStatusFailed || state.player.status == AVPlayerStatusFailed) {
            return fail(error, state.item.error.localizedDescription ?: state.player.error.localizedDescription);
        }
        if (state.item.status != AVPlayerItemStatusReadyToPlay) return 1;
        if (!state.metadataReady) {
            // Local assets only. These legacy synchronous metadata properties
            // remain available down to supported macOS deployment targets.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
            NSArray<AVAssetTrack *> *tracks = [state.item.asset tracksWithMediaType:AVMediaTypeVideo];
            if (tracks.count == 0) return fail(error, @"File has no playable video track");
            state.transform = tracks.firstObject.preferredTransform;
#pragma clang diagnostic pop
            state.metadataReady = YES;
        }
        double position = CMTimeGetSeconds(state.player.currentTime);
        double duration = CMTimeGetSeconds(state.item.duration);
        update->position = isfinite(position) ? fmax(0, position) : 0;
        update->duration = isfinite(duration) ? fmax(0, duration) : 0;
        update->playing = state.player.rate != 0;
        update->ended = update->duration > 0 && !update->playing && !state.seeking
            && update->position >= update->duration - 0.035;
        NSData *bytes = nil;
        uint32_t width = 0, height = 0;
        if (!state.seeking) {
            CMTime time = state.player.currentTime;
            if ([state.output hasNewPixelBufferForItemTime:time]) {
                CVPixelBufferRef buffer = [state.output copyPixelBufferForItemTime:time itemTimeForDisplay:NULL];
                if (buffer) {
                    CIImage *image = [[CIImage imageWithCVPixelBuffer:buffer] imageByApplyingTransform:state.transform];
                    CGRect extent = image.extent;
                    if (!CGRectIsEmpty(extent) && !CGRectIsInfinite(extent)) {
                        image = [image imageByApplyingTransform:CGAffineTransformMakeTranslation(-extent.origin.x, -extent.origin.y)];
                        double scale = fmin(1.0, 1280.0 / fmax(extent.size.width, extent.size.height));
                        image = [image imageByApplyingTransform:CGAffineTransformMakeScale(scale, scale)];
                        CGImageRef cg = [state.context createCGImage:image fromRect:image.extent];
                        if (cg) {
                            bytes = rgba_image(cg, &width, &height);
                            CGImageRelease(cg);
                        }
                    }
                    CVPixelBufferRelease(buffer);
                }
            }
        }
        if (bytes) {
            // A decoded output frame supersedes any earlier poster completion.
            state.generation++;
            if (state.posterPending) [state.generator cancelAllCGImageGeneration];
            state.posterPending = NO;
            state.needsPoster = NO;
            state.poster = nil;
            state.failure = nil;
        } else if (state.poster) {
            bytes = state.poster;
            width = state.posterWidth;
            height = state.posterHeight;
            state.poster = nil;
        } else {
            request_poster(state);
        }
        if (bytes) {
            update->pixels = malloc(bytes.length);
            if (!update->pixels) return fail(error, @"Video frame allocation failed");
            memcpy(update->pixels, bytes.bytes, bytes.length);
            update->length = bytes.length;
            update->width = width;
            update->height = height;
        } else if (state.failure) {
            return fail(error, state.failure);
        }
        return 1;
    }
}

int claudex_video_mac_seek(void *handle, double seconds, char **error) {
    @autoreleasepool {
        ClaudexVideoPlayer *state = checked(handle, error);
        if (!state) return 0;
        if (!isfinite(seconds) || seconds < 0) return fail(error, @"Invalid video seek time");
        double duration = CMTimeGetSeconds(state.item.duration);
        if (isfinite(duration) && duration > 0) seconds = fmin(seconds, duration);
        CMTime target = CMTimeMakeWithSeconds(seconds, 600);
        if (!CMTIME_IS_NUMERIC(target)) return fail(error, @"Video seek time is outside the supported range");
        state.generation++;
        NSUInteger generation = state.generation;
        [state.generator cancelAllCGImageGeneration];
        state.posterPending = NO;
        state.poster = nil;
        state.failure = nil;
        state.needsPoster = YES;
        state.seeking = YES;
        __weak ClaudexVideoPlayer *weakState = state;
        [state.player seekToTime:target
            toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero completionHandler:^(BOOL finished) {
                dispatch_async(dispatch_get_main_queue(), ^{
                    ClaudexVideoPlayer *live = weakState;
                    if (!live || live.closed || live.generation != generation) return;
                    live.seeking = NO;
                    if (!finished) live.failure = @"Video seek did not complete";
                });
            }];
        return 1;
    }
}

int claudex_video_mac_play(void *handle, char **error) {
    @autoreleasepool {
        ClaudexVideoPlayer *state = checked(handle, error);
        if (!state) return 0;
        double duration = CMTimeGetSeconds(state.item.duration);
        double position = CMTimeGetSeconds(state.player.currentTime);
        if (isfinite(duration) && duration > 0 && position >= duration - 0.035) {
            if (!claudex_video_mac_seek(handle, 0, error)) return 0;
        }
        [state.player play];
        return 1;
    }
}

int claudex_video_mac_pause(void *handle, char **error) {
    @autoreleasepool {
        ClaudexVideoPlayer *state = checked(handle, error);
        if (!state) return 0;
        [state.player pause];
        return 1;
    }
}

int claudex_video_mac_volume(void *handle, double volume, char **error) {
    @autoreleasepool {
        ClaudexVideoPlayer *state = checked(handle, error);
        if (!state) return 0;
        if (!isfinite(volume) || volume < 0 || volume > 1) return fail(error, @"Video volume must be between 0 and 1");
        state.player.volume = (float)volume;
        return 1;
    }
}

void claudex_video_mac_close(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        ClaudexVideoPlayer *state = CFBridgingRelease(handle);
        state.closed = YES;
        state.generation++;
        [state.generator cancelAllCGImageGeneration];
        [state.player pause];
        [state.item cancelPendingSeeks];
        [state.item removeOutput:state.output];
        [state.player replaceCurrentItemWithPlayerItem:nil];
        state.poster = nil;
        state.player = nil;
        state.output = nil;
        state.item = nil;
        state.generator = nil;
        state.context = nil;
    }
}

void claudex_video_mac_free(void *allocation) { free(allocation); }
