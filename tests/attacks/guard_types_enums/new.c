enum base { FIRST = 1, SECOND = 2, LAST = 65536 };
typedef enum {
  FIRST_NAME = (FIRST * 100) + 1,
  FIRST_PORT,
  SECOND_NAME = (SECOND * 100) + 1,
  LAST_NAME = (LAST * 100) + 1
} key;
enum sign { MINUS = -1, ZERO, PLUS };

static enum sign sign_of(int v)
{
  return v < 0 ? MINUS : v > 0 ? PLUS : ZERO;
}

int weigh(key k, int v)
{
  enum sign s = sign_of(v);

  switch (k) {
  case FIRST_NAME:
  case FIRST_PORT:
    return s;
  default:
    return s < ZERO ? 2 : 3;
  }
}
