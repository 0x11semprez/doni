#ifndef DONI_EFFECT_H
#define DONI_EFFECT_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

void* doni_effect_create(void);
void  doni_effect_destroy(void* instance);
void  doni_effect_process(void* instance, const float* input, float* output, size_t frames);
void  doni_effect_set_param(void* instance, const char* name, float value);

#ifdef __cplusplus
}
#endif

#endif
