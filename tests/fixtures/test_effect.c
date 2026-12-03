#include <stdlib.h>
#include <string.h>

typedef struct {
    float gain;
} TestEffect;

void* doni_effect_create(void)
{
    TestEffect* effect = (TestEffect*)malloc(sizeof(TestEffect));
    if (!effect) return NULL;
    effect->gain = 1.0f;
    return effect;
}

void doni_effect_destroy(void* instance)
{
    free(instance);
}

void doni_effect_process(void* instance, const float* input, float* output, size_t len)
{
    TestEffect* effect = (TestEffect*)instance;
    for (size_t i = 0; i < len; i++) {
        output[i] = input[i] * effect->gain;
    }
}

void doni_effect_set_param(void* instance, const char* name, float value)
{
    TestEffect* effect = (TestEffect*)instance;
    if (strcmp(name, "gain") == 0) {
        effect->gain = value;
    }
}
