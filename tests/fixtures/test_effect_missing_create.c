#include <stdlib.h>

/* Missing doni_effect_create on purpose */

void doni_effect_destroy(void* instance)
{
    (void)instance;
}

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
