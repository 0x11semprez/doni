#include <stdlib.h>

void* doni_effect_create(void)
{
    return malloc(1);
}

void doni_effect_destroy(void* instance)
{
    free(instance);
}

/* Missing doni_effect_process */

void doni_effect_set_param(void* instance, const char* name, float value)
{
    (void)instance;
    (void)name;
    (void)value;
}
