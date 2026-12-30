// The loading screen: all of the window at the start, and the empty page later if its answer takes a while.
const loadingJokes=[
 'I was faster in rust',
 'Four apps walked into a container. One walked out',
 'Skipping the intro…',
 'Asking the compiler nicely…',
 'Looking for the remote. Have you checked the sofa?',
 'Reticulating subtitles…',
 'Borrowing your films. Mutably, but only one at a time.',
 'The book was better, but it took longer to load',
 'Your watchlist called. It feels neglected.',
 'No garbage collector. Your reality shows are safe.',
 'Please be kind and rewind',
 'Unwrapping the next season. What could go wrong?',
 'Are you still watching? The server is.',
 'Convincing the films and the series to share a table…',
 'This would be instant if you had let us use unsafe',
 'Waiting for the post-credits scene…',
 'Teaching the subtitles to arrive on time…',
 'Zero-cost abstractions, full-price popcorn',
 'Just one more episode, it said, at 3 a.m.',
 'Counting the endings of the final film. Still going…',
 'It is not rust, it is patina',
 'Shushing the people in the back row…',
 'Scrolling for forty minutes, then picking the usual…',
 'Previously, on this loading screen…',
 'Turning the volume up for the whispers and down for the explosions…',
 'Dramatic pause…'
]
// Each theme tells these as well.
const themeJokes={
 hero:[
  'Sharpening the sword…',
  'Oiling the sword before it rusts…',
  'Slaying the backlog, one episode at a time',
  'Not all heroes wear capes. Some seed.',
  'Rescuing a film from the bottom of your watchlist…',
  'I could\'ve been faster in Python',
  'Starting the training montage…',
  'Arriving just in time. Dramatically, not technically.',
  'Fearlessly concurrent, mildly impatient',
  'Saving the world. Then saving your settings.',
  'The sidekick is doing most of the work…',
  'Looking for a phone booth to change in…'
 ],
 villain:[
  'Explaining the whole plan before carrying it out…',
  'Stroking the cat. The cat is in charge.',
  'So, we meet again, progress bar',
  'Rehearsing the evil laugh…',
  'You expected it to load? How adorable.',
  'Polishing the lair. The volcano gets dust everywhere.',
  'Today the watchlist. Tomorrow, the world!',
  'Curses! Buffered again!',
  'The henchmen are on their break. Please hold.',
  'I could have loaded faster. I chose not to.',
  'Spoiling the ending for the hero…',
  'Preparing to slaughtarr.'
 ]
}
let lastJoke=''
function showLoading(){
 // Never the same one twice in a row.
 const own=themeJokes[document.body.classList.contains('villain')?'villain':'hero'],jokes=[...loadingJokes,...own].filter(joke=>joke!==lastJoke)
 lastJoke=jokes[Math.floor(Math.random()*jokes.length)];$('loadingjoke').textContent=lastJoke;$('loading').hidden=false
}
function hideLoading(){$('loading').hidden=true;$('loading').classList.remove('starting')}
