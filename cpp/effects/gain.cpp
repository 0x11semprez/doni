#include "../include/doni_effect.h"
#include <cstring>

struct GainEffect {
    float gain;
};

extern "C" {

void* doni_effect_create(void) {
    auto* effect = new GainEffect();
    effect->gain = 1.0f;
    return effect;
}

void doni_effect_destroy(void* instance) {
    delete static_cast<GainEffect*>(instance);
}

void doni_effect_process(void* instance, const float* input, float* output, size_t frames) {
    auto* effect = static_cast<GainEffect*>(instance);
    for (size_t i = 0; i < frames; ++i) {
        output[i] = input[i] * effect->gain;
    }
}

void doni_effect_set_param(void* instance, const char* name, float value) {
    auto* effect = static_cast<GainEffect*>(instance);
    if (std::strcmp(name, "gain") == 0) {
        effect->gain = value;
    }
}

}
