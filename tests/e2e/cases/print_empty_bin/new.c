#include <stddef.h>
#include <stdio.h>

/* Shaped like msgpack-c's msgpack_object_print_buffer: a value passed by
 * value, printed into a buffer of buffer_size bytes. */
struct blob {
  int type;
  unsigned size;
  const char *ptr;
};

#define CHECKED(ret, call, buf, left) \
  ret = (call);                       \
  if (ret <= 0 || ret >= (int)(left)) \
    return 0;                         \
  buf += ret;                         \
  left -= ret

static int print_bytes(char *buffer, size_t buffer_size, const char *ptr, unsigned size)
{
  size_t left = buffer_size;

  for (unsigned i = 0; i < size; i++) {
    if (left <= 1)
      return 0;
    *buffer++ = ptr[i];
    left--;
  }
  *buffer = '\0';
  return (int)(buffer_size - left);
}

int print_blob(char *buffer, size_t buffer_size, struct blob o)
{
  char *aux = buffer;
  size_t left = buffer_size;
  int ret;

  if (o.type != 5) {
    CHECKED(ret, snprintf(aux, left, "nil"), aux, left);
    return (int)(buffer_size - left);
  }
  CHECKED(ret, snprintf(aux, left, "\""), aux, left);
  if (o.size > 0) {
    CHECKED(ret, print_bytes(aux, left, o.ptr, o.size), aux, left);
  }
  CHECKED(ret, snprintf(aux, left, "\""), aux, left);
  return (int)(buffer_size - left);
}
