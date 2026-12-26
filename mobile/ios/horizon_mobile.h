// The launcher's C interface (mobile/src/ios.rs).
#include <stdbool.h>
#include <stdint.h>

typedef struct {
    float width, height, scale;
    float left, top, right, bottom;
    bool dark;
} HorizonScreen;

typedef struct HorizonMobile HorizonMobile;

HorizonMobile *horizon_mobile_new(
    void *layer, const char *data, const char *shared, const char *locale,
    void (*open_url)(const char *url),
    bool (*start_game)(int argc, const char *const *argv));
void horizon_mobile_frame(HorizonMobile *app, HorizonScreen screen);
void horizon_mobile_touch(HorizonMobile *app, int phase, float x, float y);
void horizon_mobile_free(HorizonMobile *app);
