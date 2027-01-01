// Check the four adjacent ANSI colour blocks printed only after the last row.
// This reads a single saved image. No window enumeration or screen access.
#include <CoreGraphics/CoreGraphics.h>
#include <ImageIO/ImageIO.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int block(const unsigned char *p) {
    int r = p[0], g = p[1], b = p[2];
    if (r > 175 && g < 115 && b < 100) return 1;
    if (r < 130 && g > 155 && b < 135) return 2;
    if (r < 125 && g < 155 && b > 175) return 3;
    if (r > 185 && g > 165 && b < 135) return 4;
    return 0;
}

static int check(CGImageRef image) {
    size_t width = CGImageGetWidth(image), height = CGImageGetHeight(image);
    size_t scale = width / 1180;
    if ((scale != 1 && scale != 2) || width != scale * 1180 || height != scale * 760)
        return 2;
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef ctx = CGBitmapContextCreate(NULL, width, height, 8, 4 * width, space,
                          kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(space);
    if (!ctx) return 2;
    CGContextDrawImage(ctx, CGRectMake(0, 0, width, height), image);
    const unsigned char *pixels = CGBitmapContextGetData(ctx);
    size_t matched = 0;
    for (size_t y = 0; y < height; y++) {
        const unsigned char *row = pixels + y * 4 * width;
        size_t count = 0;
        int want = 1;
        for (size_t x = 0; x < width; x++) {
            int c = block(row + x * 4);
            if (c == want) count++;
            else if (count >= 12 * scale && count <= 42 * scale && c == want + 1) {
                want++;
                count = 1;
            } else {
                want = 1;
                count = (c == 1);
            }
            if (want == 4 && count >= 12 * scale) {
                matched++;
                break;
            }
        }
    }
    CGContextRelease(ctx);
    printf("%zu\n", matched);
    return matched >= 6 * scale ? 0 : 1;
}

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    CFURLRef url = CFURLCreateFromFileSystemRepresentation(NULL, (const UInt8 *)argv[1],
                                                            strlen(argv[1]), false);
    if (!url) return 2;
    CGImageSourceRef src = CGImageSourceCreateWithURL(url, NULL);
    CFRelease(url);
    if (!src) return 2;
    CGImageRef image = CGImageSourceCreateImageAtIndex(src, 0, NULL);
    CFRelease(src);
    if (!image) return 2;
    int result = check(image);
    CGImageRelease(image);
    return result;
}
