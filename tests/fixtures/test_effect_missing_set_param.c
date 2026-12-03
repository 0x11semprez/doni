#include <stdlib.h>

void* doni_effect_create(void) {
    return malloc(1);
}

void doni_effect_destroy(void* instance) {
    free(instance);
}

void doni_effect_process(void* instance, const float* input, float* output, size_t len) {
    (void)instance; (void)input; (void)output; (void)len;
}

/* Missing doni_effect_set_param */
