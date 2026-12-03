#include <stdlib.h>

void* doni_effect_create(void)
{
    return malloc(1);
}

/* Missing doni_effect_destroy */

void doni_effect_process(void* instance, const float* input, float* output, size_t len)
{
    (void)instance;
    (void)input;
    (void)output;
    (void)len;
}

void doni_effect_set_param(void* instance, const char* name, float value)
{
    (void)instance;
    (void)name;
    (void)value;
}
