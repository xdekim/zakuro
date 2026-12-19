// MetalFX frame interpolation for frame generation, called from fx.rs w/ the Metal objects MoltenVK's Vulkan ones are

#import <Metal/Metal.h>
#import <MetalFX/MetalFX.h>
#include <dlfcn.h>

// MetalFX gets loaded when there's frame generation, the app links nothing of it, and older systems lack it
static Class descriptors(void) {
    static Class found = nil;
    static int tried = 0;
    if (!tried) {
        tried = 1;
        dlopen("/System/Library/Frameworks/MetalFX.framework/MetalFX", RTLD_LAZY);
        found = NSClassFromString(@"MTLFXFrameInterpolatorDescriptor");
    }
    return found;
}

// an interpolator for pictures of width by height, retained, NULL where the system or the GPU has none
void *zakuro_fx_new(void *device, uint32_t width, uint32_t height) {
    if (@available(macOS 26.0, *)) {
        id<MTLDevice> gpu = (__bridge id<MTLDevice>)device;
        Class kind = descriptors();
        if (kind == nil || ![kind supportsDevice:gpu]) {
            return NULL;
        }
        MTLFXFrameInterpolatorDescriptor *descriptor = [kind new];
        descriptor.colorTextureFormat = MTLPixelFormatRGBA8Unorm;
        descriptor.outputTextureFormat = MTLPixelFormatRGBA8Unorm;
        descriptor.depthTextureFormat = MTLPixelFormatR32Float;
        descriptor.motionTextureFormat = MTLPixelFormatRG16Float;
        descriptor.uiTextureFormat = MTLPixelFormatRGBA8Unorm;
        descriptor.inputWidth = width;
        descriptor.inputHeight = height;
        descriptor.outputWidth = width;
        descriptor.outputHeight = height;
        id<MTLFXFrameInterpolator> interpolator = [descriptor newFrameInterpolatorWithDevice:gpu];
        if (interpolator == nil) {
            return NULL;
        }
        return (__bridge_retained void *)interpolator;
    }
    return NULL;
}

void zakuro_fx_free(void *interpolator) {
    if (interpolator != NULL) {
        CFRelease(interpolator);
    }
}

// the picture in between the last one run and color into output, on the queue after what's in it, waited for
// 0 when it went, -1 when the GPU failed
int zakuro_fx_run(void *interpolator, void *queue, void *color, void *previous, void *depth, void *motion, void *output,
                  void *ui, int reset, int reversed, float aspect, float scale_x, float scale_y) {
    if (@available(macOS 26.0, *)) {
        id<MTLFXFrameInterpolator> fx = (__bridge id<MTLFXFrameInterpolator>)interpolator;
        fx.colorTexture = (__bridge id<MTLTexture>)color;
        fx.prevColorTexture = (__bridge id<MTLTexture>)previous;
        fx.depthTexture = (__bridge id<MTLTexture>)depth;
        fx.motionTexture = (__bridge id<MTLTexture>)motion;
        fx.outputTexture = (__bridge id<MTLTexture>)output;
        fx.uiTexture = (__bridge id<MTLTexture>)ui;
        fx.uiTextureComposited = NO;
        fx.motionVectorScaleX = scale_x;
        fx.motionVectorScaleY = scale_y;
        fx.deltaTime = 1.0f / 30.0f;
        fx.nearPlane = 0.1f;
        fx.farPlane = 1000.0f;
        fx.fieldOfView = 60.0f;
        fx.aspectRatio = aspect;
        fx.depthReversed = reversed != 0;
        fx.shouldResetHistory = reset != 0;
        id<MTLCommandBuffer> commands = [(__bridge id<MTLCommandQueue>)queue commandBuffer];
        [fx encodeToCommandBuffer:commands];
        [commands commit];
        [commands waitUntilCompleted];
        return commands.error == nil ? 0 : -1;
    }
    return -1;
}

// copies one texture into another of the same size and format, for looking at what MetalFX gets
int zakuro_fx_copy(void *queue, void *from, void *to) {
    id<MTLCommandBuffer> commands = [(__bridge id<MTLCommandQueue>)queue commandBuffer];
    id<MTLBlitCommandEncoder> blit = [commands blitCommandEncoder];
    [blit copyFromTexture:(__bridge id<MTLTexture>)from toTexture:(__bridge id<MTLTexture>)to];
    [blit endEncoding];
    [commands commit];
    [commands waitUntilCompleted];
    return commands.error == nil ? 0 : -1;
}
